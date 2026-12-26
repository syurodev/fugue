//! The checklist and the note: the sealed texts the user writes.

use std::collections::HashSet;

use fugue_storage::db_error;
use fugue_storage::rusqlite::{params, OptionalExtension, Transaction};

use crate::error::{conflict, internal, invalid, Failure};
use crate::input::StepInput;
use crate::journal::{self, change_kind};
use crate::read::{finish_item, item_head, unsigned};
use crate::records::{Note, WorkItem};
use crate::seal::{self, Access};
use crate::state::bump;
use crate::store::{commit, Parts, WorkItems};
use crate::time::millis;
use crate::types::{MAX_ID_BYTES, MAX_NOTE_BYTES, MAX_STEPS, MAX_STEP_CHARS};

struct SealedStep {
    step_id: String,
    done: bool,
    sealed: Vec<u8>,
}

/// Checks, names and seals the steps in their order.
fn seal_steps(parts: &Parts, access: &Access<'_>, steps: &[StepInput]) -> Result<Vec<SealedStep>, Failure> {
    let mut seen = HashSet::with_capacity(steps.len());
    let mut sealed_steps = Vec::with_capacity(steps.len());
    for step in steps {
        let content = step.content.trim();
        if content.is_empty() || content.chars().take(MAX_STEP_CHARS + 1).count() > MAX_STEP_CHARS {
            return Err(invalid("step content must be between 1 and 300 characters"));
        }
        let step_id = match step.step_id.is_empty() {
            true => parts.new_id("generate step id")?,
            false if step.step_id.len() > MAX_ID_BYTES => return Err(invalid("step_id is too long")),
            false => step.step_id.clone(),
        };
        if !seen.insert(step_id.clone()) {
            return Err(invalid("a step_id is named twice"));
        }
        let sealed = access.seal(seal::step(&step_id), content)?;
        sealed_steps.push(SealedStep { step_id, done: step.done, sealed });
    }
    Ok(sealed_steps)
}

/// The revision the note gets when `expected` names the one it has.
fn write_note(tx: &Transaction<'_>, item_id: &str, expected: u64, sealed: &[u8]) -> Result<u64, Failure> {
    let current = tx.query_row("SELECT revision FROM work_item_notes WHERE item_id = ?1", [item_id], |row| unsigned(row, 0)).optional()?;
    let current = current.unwrap_or(0);
    if expected != current {
        return Err(conflict("note", current));
    }
    let next = current.checked_add(1).and_then(|next| i64::try_from(next).ok());
    let next = next.ok_or_else(|| internal("the note ran out of revisions"))?;
    tx.execute(
        "INSERT INTO work_item_notes (item_id, revision, sealed) VALUES (?1, ?2, ?3)
         ON CONFLICT (item_id) DO UPDATE SET revision = excluded.revision, sealed = excluded.sealed",
        params![item_id, next, sealed],
    )?;
    Ok(current + 1)
}

impl WorkItems {
    /// Replaces the checklist of an item.
    pub async fn update_steps(&self, item_id: &str, expected_revision: u64, steps: Vec<StepInput>) -> Result<WorkItem, Failure> {
        if steps.len() > MAX_STEPS {
            return Err(invalid("steps count exceeds 100"));
        }
        let item_id = item_id.to_owned();
        self.db(move |parts, conn| {
            let access = Access::new(&parts.vault);
            access.require_unlocked()?;
            let sealed_steps = seal_steps(parts, &access, &steps)?;
            let tx = conn.transaction().map_err(|err| db_error("begin update steps", err))?;
            let (_, current) = item_head(&tx, &item_id)?;
            if current != expected_revision {
                return Err(conflict("work item", current));
            }
            tx.execute("DELETE FROM work_item_steps WHERE item_id = ?1", [&item_id])?;
            for (position, step) in sealed_steps.iter().enumerate() {
                // The ids of this item are gone: one that is still there is another item's.
                let taken: bool =
                    tx.query_row("SELECT EXISTS (SELECT 1 FROM work_item_steps WHERE step_id = ?1)", [&step.step_id], |row| row.get(0))?;
                if taken {
                    return Err(invalid("a step_id belongs to another work item"));
                }
                tx.execute(
                    "INSERT INTO work_item_steps (step_id, item_id, position, done, sealed) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![step.step_id, item_id, i64::try_from(position).unwrap_or(i64::MAX), step.done, step.sealed],
                )?;
            }
            bump(parts, &tx, &item_id, expected_revision)?;
            finish_item(parts, &access, tx, &item_id, change_kind::STEPS_UPDATED)
        })
        .await
    }

    /// Writes the note of an item; `expected_revision` is 0 for the first one. An empty text
    /// clears it: it is stored as an empty column, which both hosts read as an empty note.
    pub async fn update_note(&self, item_id: &str, expected_revision: u64, markdown: String) -> Result<Note, Failure> {
        if markdown.len() > MAX_NOTE_BYTES {
            return Err(invalid("note exceeds 64 KiB limit"));
        }
        let item_id = item_id.to_owned();
        self.db(move |parts, conn| {
            let access = Access::new(&parts.vault);
            access.require_unlocked()?;
            let sealed = match markdown.is_empty() {
                true => Vec::new(),
                false => access.seal(seal::note(&item_id), &markdown)?,
            };
            let tx = conn.transaction().map_err(|err| db_error("begin update note", err))?;
            let (workspace_id, _) = item_head(&tx, &item_id)?;
            let revision = write_note(&tx, &item_id, expected_revision, &sealed)?;
            let now = parts.clock.now();
            tx.execute("UPDATE work_items SET updated_at = ?1 WHERE item_id = ?2", params![millis(now), item_id])?;
            let change = journal::append(&tx, &item_id, &workspace_id, change_kind::NOTE_UPDATED, now)?;
            access.held(|| commit(tx))?;
            parts.events.changed(&change);
            Ok(Note { revision, markdown })
        })
        .await
    }
}

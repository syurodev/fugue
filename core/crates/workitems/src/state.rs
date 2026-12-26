//! The changes of an item's own row: its local status, the archive and the roots it needs.

use fugue_platform::errcode::{Code, Error};
use fugue_storage::db_error;
use fugue_storage::rusqlite::{params, Transaction};

use crate::error::{conflict, internal, invalid, not_found, root_not_in_workspace, Failure};
use crate::journal::change_kind;
use crate::read::{finish_item, item_head, unsigned, word};
use crate::records::WorkItem;
use crate::seal::Access;
use crate::store::{Parts, WorkItems};
use crate::time::millis;
use crate::types::{Kind, StatusCategory, MAX_ROOTS, MAX_ROOT_NAME_BYTES};

fn next_revision(current: u64) -> Result<i64, Failure> {
    let next = current.checked_add(1).and_then(|next| i64::try_from(next).ok());
    next.ok_or_else(|| internal("the work item ran out of revisions"))
}

/// Takes the next revision of an item that still has `expected`.
pub(crate) fn bump(parts: &Parts, tx: &Transaction<'_>, item_id: &str, expected: u64) -> Result<(), Failure> {
    let next = next_revision(expected)?;
    let changed = tx.execute(
        "UPDATE work_items SET revision = ?1, updated_at = ?2 WHERE item_id = ?3 AND revision = ?4",
        params![next, millis(parts.clock.now()), item_id, next - 1],
    )?;
    match changed {
        0 => Err(conflict("work item", expected)),
        _ => Ok(()),
    }
}

fn check_revision(tx: &Transaction<'_>, item_id: &str, expected: u64) -> Result<(), Failure> {
    let (_, current) = item_head(tx, item_id)?;
    match current == expected {
        true => Ok(()),
        false => Err(conflict("work item", current)),
    }
}

/// The names trimmed, each once, in the order given.
fn normalize_roots(roots: Vec<String>) -> Result<Vec<String>, Failure> {
    if roots.len() > MAX_ROOTS {
        return Err(invalid("too many roots"));
    }
    let mut names: Vec<String> = Vec::with_capacity(roots.len());
    for root in roots {
        let name = root.trim();
        if name.is_empty() {
            return Err(invalid("root name cannot be empty"));
        }
        if name.len() > MAX_ROOT_NAME_BYTES {
            return Err(invalid("root name is too long"));
        }
        if !names.iter().any(|seen| seen == name) {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

impl WorkItems {
    /// Sets the status group of a local item. It works while the vault is locked.
    pub async fn set_local_status(&self, item_id: &str, expected_revision: u64, status: StatusCategory) -> Result<WorkItem, Failure> {
        let item_id = item_id.to_owned();
        self.db(move |parts, conn| {
            let access = Access::new(&parts.vault);
            let tx = conn.transaction().map_err(|err| db_error("begin set local status", err))?;
            let row = tx.query_row("SELECT kind, revision FROM work_items WHERE item_id = ?1", [&item_id], |row| {
                Ok((word(row, 0, Kind::parse)?, unsigned(row, 1)?))
            });
            let (kind, current) = match row {
                Err(fugue_storage::rusqlite::Error::QueryReturnedNoRows) => return Err(not_found("work item not found")),
                row => row?,
            };
            if kind != Kind::Local {
                return Err(invalid("cannot set local status on a jira work item"));
            }
            if current != expected_revision {
                return Err(conflict("work item", current));
            }
            bump(parts, &tx, &item_id, expected_revision)?;
            tx.execute("UPDATE work_items SET status_category = ?1 WHERE item_id = ?2", params![status.as_str(), item_id])?;
            finish_item(parts, &access, tx, &item_id, change_kind::STATUS_UPDATED)
        })
        .await
    }

    /// Archives an item; its links, steps and note stay.
    pub async fn archive_work_item(&self, item_id: &str, expected_revision: u64) -> Result<WorkItem, Failure> {
        self.set_archived(item_id, expected_revision, true).await
    }

    /// Brings an archived item back.
    pub async fn restore_work_item(&self, item_id: &str, expected_revision: u64) -> Result<WorkItem, Failure> {
        self.set_archived(item_id, expected_revision, false).await
    }

    async fn set_archived(&self, item_id: &str, expected_revision: u64, archive: bool) -> Result<WorkItem, Failure> {
        let item_id = item_id.to_owned();
        self.db(move |parts, conn| {
            let access = Access::new(&parts.vault);
            let tx = conn.transaction().map_err(|err| db_error("begin archive state", err))?;
            check_revision(&tx, &item_id, expected_revision)?;
            let now = millis(parts.clock.now());
            let next = next_revision(expected_revision)?;
            tx.execute(
                "UPDATE work_items SET archived_at = ?1, revision = ?2, updated_at = ?3 WHERE item_id = ?4",
                params![archive.then_some(now), next, now, item_id],
            )?;
            let kind = if archive { change_kind::ARCHIVED } else { change_kind::RESTORED };
            finish_item(parts, &access, tx, &item_id, kind)
        })
        .await
    }

    /// Replaces the roots an item needs after checking that the item's workspace has each. With
    /// one that it has not, nothing is written.
    pub async fn set_roots(&self, item_id: &str, expected_revision: u64, roots: Vec<String>) -> Result<WorkItem, Failure> {
        let names = normalize_roots(roots)?;
        let id = item_id.to_owned();
        let workspace_id = self
            .db(move |_, conn| {
                let (workspace_id, current) = item_head(conn, &id)?;
                match current == expected_revision {
                    true => Ok(workspace_id),
                    false => Err(conflict("work item", current)),
                }
            })
            .await?;
        for name in &names {
            let known = self.parts.roots.has_root(&workspace_id, name).await;
            if !known.map_err(|err| Error::wrap(Code::Internal, "check workspace root", err))? {
                return Err(root_not_in_workspace(name));
            }
        }
        let item_id = item_id.to_owned();
        self.db(move |parts, conn| {
            let access = Access::new(&parts.vault);
            let tx = conn.transaction().map_err(|err| db_error("begin set roots", err))?;
            check_revision(&tx, &item_id, expected_revision)?;
            tx.execute("DELETE FROM work_item_roots WHERE item_id = ?1", [&item_id])?;
            for name in &names {
                tx.execute("INSERT INTO work_item_roots (item_id, root_name) VALUES (?1, ?2)", params![item_id, name])?;
            }
            bump(parts, &tx, &item_id, expected_revision)?;
            finish_item(parts, &access, tx, &item_id, change_kind::ROOTS_UPDATED)
        })
        .await
    }
}

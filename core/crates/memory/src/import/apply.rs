//! Writes the chosen entries of a preview in one transaction. Ids, authors, verification and
//! validity come from the reviewed file; anchors are hashed again in the target workspace.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_storage::rusqlite::Connection;

use super::{ApplyInput, ApplyResult, Choice, ImportChoice, ImportClass, Preview, PreviewItem};
use crate::checks::{check, Candidate, LABEL_CHARS};
use crate::entry::{Anchor, Entry, Operation, Provenance, Validity};
use crate::error::{coded, contains_secret, import_invalid, invalid, too_large, Failure};
use crate::freshness::{self, Files};
use crate::sql::{self, EntryRow};
use crate::store::{blocking, require, Memory};
use crate::write::{anchor_names, ensure_label_free};

const MAX_IMPORT_FILE_BYTES: usize = 1024;

/// One entry to write.
struct Plan {
    entry: Entry,
    /// The label of a rename, or the entry's.
    label: String,
    keep_both: bool,
    anchors: Vec<Anchor>,
}

impl Memory {
    /// Applies `preview`. Everything is written or nothing is.
    pub(crate) async fn apply(&self, preview: Arc<Preview>, input: ApplyInput) -> Result<ApplyResult, Failure> {
        require(&[&input.workspace_id], "workspace_id is required")?;
        if preview.damaged {
            return Err(import_invalid("the import file is damaged, so nothing of it can be applied"));
        }
        let provenance = self.provenance(&input)?;
        // The plan copies the entries of the preview, which may be large.
        let (shown, choices) = (Arc::clone(&preview), input.choices);
        let (mut plans, skipped, revisions, valid) = blocking(move || {
            let (plans, skipped) = plan(&shown, &choices)?;
            Ok::<_, Failure>((plans, skipped, shown.revisions.clone(), shown.valid.clone()))
        })
        .await??;
        let workspace_id = input.workspace_id;
        // Without the workspace no file of it can be read: nothing is written, and the preview
        // stays for another try.
        let mut files = Files::new(Ok(self.parts.workspaces.open(&workspace_id).await?));
        let (mut plans, files) = blocking(move || {
            for plan in &mut plans {
                plan.anchors = hash_again(&mut files, &plan.entry.anchors);
            }
            (plans, files)
        })
        .await?;
        let (rows, added, updated) = self
            .db(move |memory, conn| {
                let tx = conn.transaction()?;
                unchanged(&tx, &workspace_id, &revisions, &valid)?;
                let mut written = Vec::with_capacity(plans.len());
                let (mut added, mut updated) = (0, 0);
                for plan in plans.drain(..) {
                    let exists = revisions.contains_key(&plan.entry.id);
                    let (op, row) = memory.import(&tx, &workspace_id, plan, exists, &provenance)?;
                    if op == Operation::Add {
                        added += 1;
                    } else {
                        updated += 1;
                    }
                    written.push((op, row));
                }
                tx.commit()?;
                for (op, row) in &written {
                    memory.announce(conn, *op, row);
                }
                Ok((written.into_iter().map(|(_, row)| row).collect::<Vec<_>>(), added, updated))
            })
            .await?;
        // Read again: the answer says what the files are now, not what was hashed before the
        // writes. They are made, so a file system that stops answering shows them as stale.
        let mut files = files;
        files.forget();
        let files = files.read_within(freshness::names(&rows), self.parts.limits.file_time).await;
        let mut files = files.unwrap_or_else(|_| Files::unopened());
        let written = blocking(move || rows.into_iter().map(|row| files.entry(row)).collect()).await?;
        Ok(ApplyResult { written, added, updated, skipped })
    }

    /// The file name is stored and shown, so it is checked (docs/adr/0016).
    fn provenance(&self, input: &ApplyInput) -> Result<Provenance, Failure> {
        let name = match input.import_file.trim() {
            "" => "import",
            name => name,
        };
        if let Some(kind) = self.parts.scanner.kinds(name).first() {
            return Err(contains_secret(kind));
        }
        if name.len() > MAX_IMPORT_FILE_BYTES {
            return Err(too_large("memory import file name exceeds size limit"));
        }
        Ok(Provenance { principal: input.principal.clone(), import_file: name.to_owned(), ..Provenance::default() })
    }

    /// One entry, with the checks of a write and without the rate limit.
    fn import(
        &self,
        conn: &Connection,
        workspace_id: &str,
        plan: Plan,
        exists: bool,
        provenance: &Provenance,
    ) -> Result<(Operation, EntryRow), Failure> {
        let (id, label, new) = if plan.keep_both {
            (self.new_id()?, free_label(conn, workspace_id, &plan.entry.label)?, true)
        } else {
            (plan.entry.id.clone(), plan.label, !exists)
        };
        let entry = plan.entry;
        let candidate = Candidate {
            kind: Some(entry.kind),
            label: &label,
            summary: &entry.summary,
            body: &entry.body,
            keywords: &entry.keywords,
            anchors: anchor_names(&entry.anchors),
            invalid_reason: &entry.invalid_reason,
            superseded_by: &entry.superseded_by,
            content: true,
        };
        check(&*self.parts.scanner, &candidate)?;
        if entry.validity == Validity::Valid {
            ensure_label_free(conn, workspace_id, &label, &id)?;
            self.ensure_room(conn, workspace_id, &id)?;
        }
        let mut row = EntryRow {
            id,
            workspace_id: workspace_id.to_owned(),
            kind: entry.kind,
            label,
            summary: entry.summary,
            body: entry.body,
            keywords: entry.keywords,
            anchors: plan.anchors,
            author: entry.author,
            verified: entry.verified,
            validity: entry.validity,
            invalid_reason: entry.invalid_reason,
            superseded_by: entry.superseded_by,
            provenance: provenance.clone(),
            revision: 1,
            updated_at: self.now().millis(),
        };
        let op = if new {
            sql::insert(conn, &row)?;
            Operation::Add
        } else {
            row.revision = sql::load(conn, workspace_id, &row.id)?.revision + 1;
            sql::unindex(conn, workspace_id, &row.id)?;
            sql::update(conn, &row)?;
            Operation::Update
        };
        if row.validity == Validity::Valid {
            sql::index(conn, &row.id)?;
        }
        sql::record(conn, op, &row, "")?;
        Ok((op, row))
    }
}

/// What the choices ask for, and how many items are left alone.
fn plan(preview: &Preview, choices: &[Choice]) -> Result<(Vec<Plan>, u64), Failure> {
    let mut chosen = HashMap::with_capacity(choices.len());
    for choice in choices {
        require(&[&choice.item_id], "import choice item_id is required")?;
        if chosen.insert(choice.item_id.as_str(), choice).is_some() {
            return Err(invalid("duplicate import choice item_id"));
        }
    }
    let (mut plans, mut skipped) = (Vec::new(), 0);
    for item in &preview.items {
        let given = chosen.remove(item.item_id.as_str());
        if item.class == ImportClass::Rejected {
            skipped += 1;
            continue;
        }
        let (choice, new_label) = match given.and_then(|given| given.choice.map(|choice| (choice, given.new_label.as_str()))) {
            Some(given) => given,
            None => (item.default_choice, ""),
        };
        allowed(item, choice, new_label)?;
        if matches!(choice, ImportChoice::Skip | ImportChoice::KeepLocal) {
            skipped += 1;
            continue;
        }
        let entry = item.imported.clone().ok_or_else(|| invalid("import item is missing imported entry"))?;
        let label = if choice == ImportChoice::Rename { new_label.to_owned() } else { entry.label.clone() };
        plans.push(Plan { entry, label, keep_both: choice == ImportChoice::KeepBoth, anchors: Vec::new() });
    }
    if !chosen.is_empty() {
        return Err(invalid("import choice references unknown item_id"));
    }
    Ok((plans, skipped))
}

fn allowed(item: &PreviewItem, choice: ImportChoice, new_label: &str) -> Result<(), Failure> {
    use ImportChoice::{KeepBoth, KeepLocal, Rename, Skip, TakeImported};
    let (name, allowed): (&str, &[ImportChoice]) = match item.class {
        ImportClass::Rejected => return Ok(()),
        ImportClass::Skip => ("skipped", &[Skip, KeepLocal]),
        ImportClass::Add => ("add", &[TakeImported, Skip, KeepLocal]),
        ImportClass::Conflict => ("conflict", &[KeepLocal, Skip, TakeImported, KeepBoth]),
        ImportClass::LabelConflict => {
            if choice == Rename {
                return require(&[new_label], "new_label is required for rename choice");
            }
            ("label conflict", &[Skip, KeepLocal])
        }
    };
    if allowed.contains(&choice) {
        return Ok(());
    }
    Err(invalid(&format!("invalid choice for {name} import item")))
}

/// The hashes of the file are not taken over: an anchor that cannot be read here has none.
fn hash_again(files: &mut Files, anchors: &[Anchor]) -> Vec<Anchor> {
    anchors
        .iter()
        .map(|anchor| Anchor { content_hash: files.hash(&anchor.root_name, &anchor.rel_path).unwrap_or_default(), ..anchor.clone() })
        .collect()
}

/// Whether the workspace holds exactly the entries, revisions and valid set of the preview.
fn unchanged(conn: &Connection, workspace_id: &str, revisions: &BTreeMap<String, u64>, valid: &[String]) -> Result<(), Failure> {
    let mut statement = conn.prepare("SELECT id, revision, validity FROM workspace_memory_entries WHERE workspace_id = ?1")?;
    let rows = statement
        .query_map([workspace_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?.unsigned_abs(), row.get::<_, String>(2)?)))?;
    let mut now_revisions = BTreeMap::new();
    let mut now_valid = Vec::new();
    for row in rows {
        let (id, revision, validity) = row?;
        if validity == Validity::Valid.as_str() {
            now_valid.push(id.clone());
        }
        now_revisions.insert(id, revision);
    }
    now_valid.sort();
    if now_revisions != *revisions || now_valid != valid {
        return Err(coded(Code::MemoryImportStale, "workspace memory changed since import preview"));
    }
    Ok(())
}

/// ` (imported)`, then ` (imported 2)` and so on, within the label limit.
fn free_label(conn: &Connection, workspace_id: &str, base: &str) -> Result<String, Failure> {
    let mut number = 1_u64;
    loop {
        let suffix = if number == 1 { " (imported)".to_owned() } else { format!(" (imported {number})") };
        let room = LABEL_CHARS.saturating_sub(suffix.chars().count());
        let label = match base.char_indices().nth(room) {
            Some((end, _)) => format!("{}{suffix}", base[..end].trim_end_matches(' ')),
            None => format!("{base}{suffix}"),
        };
        match ensure_label_free(conn, workspace_id, &label, "") {
            Ok(()) => return Ok(label),
            Err(failure) if failure.code() == Code::MemoryLabelTaken => number += 1,
            Err(failure) => return Err(failure),
        }
    }
}

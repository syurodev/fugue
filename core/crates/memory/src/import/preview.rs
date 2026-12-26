//! Classifies every entry of a file against the workspace, without writing, and records what the
//! workspace held so that an apply can tell whether it changed.

use std::collections::{BTreeMap, HashMap, HashSet};

use fugue_platform::errcode::Code;
use fugue_storage::rusqlite::OptionalExtension;

use super::decode::{self, Block, Decoded};
use super::{ImportChoice, ImportClass, Preview, PreviewItem};
use crate::checks::{check, Candidate};
use crate::entry::{Entry, Validity};
use crate::error::{import_invalid, limit_reached, Failure};
use crate::freshness::{self, Files};
use crate::read::{rows, ListFilter};
use crate::sql::EntryRow;
use crate::store::{blocking, require, Memory};
use crate::write::anchor_names;

/// The longest heading, or workspace name, of a file that is shown back.
const MAX_SHOWN_BYTES: usize = 1024;

/// Said after the reason of the block where a damaged file stops.
const DAMAGED: &str = "; nothing after it was read, and nothing of this file can be applied";

/// What the classification of one entry depends on: the workspace and the entries before it.
struct Target {
    workspace_id: String,
    by_id: HashMap<String, EntryRow>,
    /// Label to id.
    valid_labels: HashMap<String, String>,
    /// Ids of the file that another workspace uses.
    foreign: HashSet<String>,
    seen: HashSet<String>,
    planned_labels: HashSet<String>,
    planned: u64,
    valid_count: u64,
    most_valid: u64,
}

impl Memory {
    /// The entries of `content` compared with the workspace.
    pub(crate) async fn preview(&self, workspace_id: &str, content: Vec<u8>) -> Result<Preview, Failure> {
        require(&[workspace_id], "workspace_id is required")?;
        // An unknown workspace is said before the file is read.
        drop(self.parts.workspaces.open(workspace_id).await?);
        let decoded = blocking(move || decode::file(&content)).await??;
        let ids: Vec<String> = decoded.blocks.iter().filter_map(|b| b.entry.as_ref().ok()).map(|e| e.id.clone()).collect();
        let filter = ListFilter { workspace_id: workspace_id.to_owned(), ..ListFilter::default() };
        let (most_valid, most_bytes) = (self.parts.limits.valid_entries_per_workspace, self.parts.limits.preview_bytes);
        let (existing, foreign) = self
            .db(move |_, conn| {
                let mut foreign = HashSet::new();
                let mut elsewhere = conn.prepare("SELECT 1 FROM workspace_memory_entries WHERE id = ?1 AND workspace_id != ?2")?;
                for id in ids {
                    if elsewhere.query_row([&id, &filter.workspace_id], |_| Ok(())).optional()?.is_some() {
                        foreign.insert(id);
                    }
                }
                Ok((rows(conn, &filter)?, foreign))
            })
            .await?;
        let files = Files::new(Ok(self.parts.workspaces.open(workspace_id).await?));
        let (memory, workspace_id) = (self.clone(), workspace_id.to_owned());
        let (mut preview, local) = blocking(move || {
            let mut target = Target::new(workspace_id, existing, foreign, most_valid);
            let revisions: BTreeMap<String, u64> = target.by_id.values().map(|row| (row.id.clone(), row.revision)).collect();
            let mut valid: Vec<String> = target.valid_labels.values().cloned().collect();
            valid.sort();
            let Decoded { workspace, exported_at, blocks, damaged } = decoded;
            // Many items may meet one entry of the workspace, each with its own copy of it.
            let (mut items, mut held) = (Vec::with_capacity(blocks.len()), 0);
            for (at, block) in blocks.into_iter().enumerate() {
                let item = memory.classify(at, block, &mut target);
                held += item.bytes();
                if held > most_bytes {
                    return Err(import_invalid("memory import preview is too large"));
                }
                items.push(item);
            }
            if damaged {
                // Nothing of it is offered.
                for item in &mut items {
                    item.default_choice = ImportChoice::Skip;
                }
                if let Some(last) = items.last_mut() {
                    last.reject_reason.push_str(DAMAGED);
                }
            }
            // Only the entries an item shows have their files read.
            let shown = items.iter().filter_map(|item| item.local.as_ref());
            let local: Vec<EntryRow> = shown.filter_map(|local| target.by_id.get(&local.id).cloned()).collect();
            let preview = Preview { workspace_name: memory.shown(&workspace), exported_at, items, revisions, valid, damaged };
            Ok::<_, Failure>((preview, local))
        })
        .await??;
        let anchors = local.iter().flat_map(|row| &row.anchors);
        let names = anchors.map(|anchor| (anchor.root_name.clone(), anchor.rel_path.clone())).collect();
        let mut files = files.read_within(names, self.parts.limits.file_time).await?;
        blocking(move || {
            let mut local = local.into_iter();
            for shown in preview.items.iter_mut().filter_map(|item| item.local.as_mut()) {
                if let Some(row) = local.next() {
                    *shown = files.entry(row);
                }
            }
            preview
        })
        .await
    }

    fn classify(&self, at: usize, block: Block, target: &mut Target) -> PreviewItem {
        let mut item = PreviewItem {
            item_id: format!("item-{}", at + 1),
            entry_id: String::new(),
            label: String::new(),
            class: ImportClass::Rejected,
            default_choice: ImportChoice::Skip,
            reject_reason: String::new(),
            local: None,
            imported: None,
        };
        let mut entry = match block.entry {
            Ok(entry) => *entry,
            Err(reason) => {
                item.label = self.shown(&block.label);
                item.reject_reason = reason;
                return item;
            }
        };
        entry.workspace_id = target.workspace_id.clone();
        let checked = self.check_imported(&entry);
        item.entry_id = self.safe(&entry.id);
        if let Err(failure) = &checked {
            if failure.code() == Code::MemoryContainsSecret {
                item.label = self.shown(&entry.label);
                item.reject_reason = failure.to_string();
                return item;
            }
        }
        let refused = match checked {
            Err(failure) => Some(failure.to_string()),
            Ok(()) if !target.seen.insert(entry.id.clone()) => Some("duplicate entry id in import file".to_owned()),
            // The id is the key of the whole table (docs/adr/0016).
            Ok(()) if target.foreign.contains(&entry.id) => Some("entry id is already used by another workspace".to_owned()),
            Ok(()) => None,
        };
        match refused {
            Some(reason) => item.reject_reason = reason,
            None => match target.by_id.get(&entry.id).map(|local| (local.clone(), same(local, &entry))) {
                Some((local, true)) => {
                    item.class = ImportClass::Skip;
                    item.local = Some(plain(local));
                }
                Some((local, false)) => target.existing(&mut item, &local, &entry),
                None => target.new_entry(&mut item, &entry),
            },
        }
        // A rejected entry is named and no more: nothing of it is kept.
        if item.class == ImportClass::Rejected {
            item.label = self.shown(&entry.label);
        } else {
            item.label = entry.label.clone();
            item.imported = Some(entry);
        }
        item
    }

    fn safe(&self, text: &str) -> String {
        if self.parts.scanner.kinds(text).is_empty() {
            text.to_owned()
        } else {
            String::new()
        }
    }

    /// Text of the file that no check has bounded, as it is shown back: nothing when it holds a
    /// secret, else its start. It is scanned whole, so that no cut leaves part of a secret.
    fn shown(&self, text: &str) -> String {
        let mut text = self.safe(text);
        let mut cut = text.len().min(MAX_SHOWN_BYTES);
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.shrink_to_fit();
        text
    }

    /// The checks of a write, and the id, which the file chooses.
    fn check_imported(&self, entry: &Entry) -> Result<(), Failure> {
        let candidate = Candidate {
            kind: Some(entry.kind),
            label: &entry.label,
            summary: &entry.summary,
            body: &entry.body,
            keywords: &entry.keywords,
            anchors: anchor_names(&entry.anchors),
            invalid_reason: &entry.invalid_reason,
            superseded_by: &entry.superseded_by,
            content: true,
        };
        if let Some(kind) = self.parts.scanner.kinds(&entry.id).first() {
            return Err(crate::error::contains_secret(kind));
        }
        check(&*self.parts.scanner, &candidate)
    }
}

/// The row without a look at its files.
fn plain(row: EntryRow) -> Entry {
    freshness::entry(row, Vec::new(), crate::entry::Freshness::Unknown)
}

fn same(local: &EntryRow, imported: &Entry) -> bool {
    local.kind == imported.kind
        && local.label == imported.label
        && local.summary == imported.summary
        && local.body == imported.body
        && local.keywords == imported.keywords
        && local.anchors == imported.anchors
        && local.author == imported.author
        && local.verified == imported.verified
        && local.validity == imported.validity
        && local.invalid_reason == imported.invalid_reason
        && local.superseded_by == imported.superseded_by
}

impl Target {
    fn new(workspace_id: String, existing: Vec<EntryRow>, foreign: HashSet<String>, most_valid: u64) -> Self {
        let valid_labels: HashMap<String, String> =
            existing.iter().filter(|row| row.validity == Validity::Valid).map(|row| (row.label.clone(), row.id.clone())).collect();
        Self {
            workspace_id,
            valid_count: valid_labels.len() as u64,
            valid_labels,
            by_id: existing.into_iter().map(|row| (row.id.clone(), row)).collect(),
            foreign,
            seen: HashSet::new(),
            planned_labels: HashSet::new(),
            planned: 0,
            most_valid,
        }
    }

    /// The valid entry that holds the label.
    fn holder(&self, label: &str) -> Option<&EntryRow> {
        self.valid_labels.get(label).and_then(|id| self.by_id.get(id))
    }

    /// Counts one more valid entry, unless the workspace is full.
    fn take_room(&mut self, item: &mut PreviewItem) -> bool {
        if self.valid_count + self.planned >= self.most_valid {
            item.reject_reason = limit_reached().to_string();
            return false;
        }
        self.planned += 1;
        true
    }

    fn existing(&mut self, item: &mut PreviewItem, local: &EntryRow, imported: &Entry) {
        if imported.validity == Validity::Valid {
            if let Some(holder) = self.holder(&imported.label).filter(|holder| holder.id != imported.id) {
                item.class = ImportClass::LabelConflict;
                item.local = Some(plain(holder.clone()));
                return;
            }
        }
        if local.validity != Validity::Valid && imported.validity == Validity::Valid && !self.take_room(item) {
            return;
        }
        item.class = ImportClass::Conflict;
        item.default_choice = if imported.updated_at > crate::time::Time::from_millis(local.updated_at) {
            ImportChoice::TakeImported
        } else {
            ImportChoice::KeepLocal
        };
        item.local = Some(plain(local.clone()));
    }

    fn new_entry(&mut self, item: &mut PreviewItem, imported: &Entry) {
        if imported.validity == Validity::Valid {
            if let Some(holder) = self.holder(&imported.label) {
                item.class = ImportClass::LabelConflict;
                item.local = Some(plain(holder.clone()));
                return;
            }
            if self.planned_labels.contains(&imported.label) {
                item.class = ImportClass::LabelConflict;
                return;
            }
            if !self.take_room(item) {
                return;
            }
            self.planned_labels.insert(imported.label.clone());
        }
        item.class = ImportClass::Add;
        item.default_choice = ImportChoice::TakeImported;
    }
}

//! What the reader is using does not close by itself (FUG-644). The host says whether a group, a nested list or a
//! thought is open until the reader chooses, and it folds four neighbours of one kind into one closed line, so a line
//! the reader opened could go away under them. A press inside a row, or a selection, counts as the choice to keep open
//! what is open there.

use super::*;
use fugue_hostlink::pb::transcript::TranscriptGroupEntry;
use std::collections::HashSet;

/// The key of a fold's open state: its entry's key is only unique in its group.
pub fn fold_key(group_key: &str, entry: &TranscriptGroupEntry) -> String {
    format!("{group_key}/{}", entry.key)
}

/// The key of the open state of the items nested under a subagent line.
pub fn nested_key(item_id: &str) -> String {
    format!("nested:{item_id}")
}

impl RowsState {
    /// Whether a fold shows its lines: what the reader chose, else whether they opened a line that is in it now.
    pub fn fold_is_open(&self, group_key: &str, entry: &TranscriptGroupEntry) -> bool {
        self.is_open(&fold_key(group_key, entry), self.fold_default(entry))
    }

    /// What a fold is until the reader presses it.
    pub fn fold_default(&self, entry: &TranscriptGroupEntry) -> bool {
        entry.item_ids.iter().any(|id| self.open.get(&crate::tool_toggle_key(id)).copied().unwrap_or(false))
    }

    /// The reader uses something in the row at `ix`: what is open there stays open until they close it.
    pub fn keep_open_at(&mut self, ix: usize) {
        for key in self.rows.get(ix).map(|row| self.open_in(row)).unwrap_or_default() {
            self.open.entry(key).or_insert(true);
        }
    }

    /// As `keep_open_at` for every row: a selection can span rows, and says nothing of which.
    pub fn keep_open(&mut self) {
        for ix in 0..self.rows.len() {
            self.keep_open_at(ix);
        }
    }

    /// `apply`, noting what the new rows close by themselves: it counts as pressed now, so that a view rolls it up
    /// instead of cutting it away. Only the rows the host gives again can have changed.
    pub(super) fn apply_marking_folds(&mut self, kind: Kind, window: RowsWindow) -> Change {
        let given: HashSet<String> = window.rows.iter().map(|row| row.key.clone()).collect();
        let was = self.open_among(&given);
        let change = self.apply(kind, window);
        let now = std::time::Instant::now();
        for key in was.difference(&self.open_among(&given)) {
            self.presses.press(key, now);
        }
        change
    }

    fn open_among(&self, rows: &HashSet<String>) -> HashSet<String> {
        self.rows.iter().filter(|row| rows.contains(&row.key)).flat_map(|row| self.open_in(row)).collect()
    }

    /// The keys of what is open in a row and could be closed by the host.
    fn open_in(&self, row: &TranscriptRowRecord) -> Vec<String> {
        let mut keys: Vec<String> = names(row).into_iter().filter(|id| self.thought_is_open(id)).map(Self::thought_toggle_key).collect();
        let Some(group) = row.group.as_ref().filter(|group| self.is_open(&row.key, group.open_by_default)) else { return keys };
        keys.push(row.key.clone());
        for entry in &group.entries {
            if entry.summary && self.fold_is_open(&row.key, entry) {
                keys.push(fold_key(&row.key, entry));
            }
            let nested = nested_key(&entry.item_id);
            if !entry.child_item_ids.is_empty() && self.is_open(&nested, entry.nested_open_by_default) {
                keys.push(nested);
            }
        }
        keys
    }
}

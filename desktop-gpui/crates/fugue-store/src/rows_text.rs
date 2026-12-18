//! The text of messages in `RowsState` (FUG-409): which messages are read, what a text read, an item event, a
//! snapshot or a delta sets, and how much text is held. The rows response carries no message text, so a message
//! is read by `TranscriptItem` once per revision and only near the rows in view; a delta or an event can set a
//! text without a read.
//!
//! TODO(FUG-410): a stopgap until the host puts the text in the rows; then none of this reading is needed.

use super::*;

/// The bytes of message text held before the ones far from the view are dropped (they are read again when seen).
const TEXT_BUDGET: usize = 32 * 1024 * 1024;
/// The deltas kept for items no list names yet.
const MAX_STASH: usize = 64;

impl RowsState {
    pub(super) fn budget(&self) -> usize {
        if self.budget == 0 {
            TEXT_BUDGET
        } else {
            self.budget
        }
    }

    /// Smaller than the default, for tests of the eviction.
    #[cfg(test)]
    pub(super) fn set_budget(&mut self, bytes: usize) {
        self.budget = bytes;
    }

    /// The messages near the view whose text is missing or older than their row, newest first, a few at a time.
    pub(super) fn text_reads(&mut self) -> Vec<Read> {
        let mut out = Vec::new();
        let near = self.near();
        for row in self.rows[near].iter().rev().filter(|row| matches!(row.r#type.as_str(), "user" | "assistant")) {
            if self.fetching.len() >= ITEM_READS {
                break;
            }
            let Some(item) = self.items.get(&row.item_id) else { continue };
            let held = self.texts.get(&row.item_id).map(|t| t.revision);
            let stale = held.is_none_or(|r| r < item.revision);
            if item.sequence == 0
                || !stale
                || self.fetching.contains_key(&row.item_id)
                || self.cooling.contains(&row.item_id)
                || self.tried.get(&row.item_id) == Some(&item.revision)
            {
                continue;
            }
            self.fetching.insert(row.item_id.clone(), item.revision);
            out.push(Read::Item { item_id: row.item_id.clone() });
        }
        out
    }

    /// The text of a message read by `TranscriptItem`. A failed read is asked again after the next event or move of
    /// the view, not at once.
    pub fn on_item(&mut self, session: &str, item_id: &str, result: Result<ItemText, RpcFailure>) -> Step {
        let mut step = Step::default();
        if self.session.as_deref() != Some(session) {
            return step;
        }
        let asked = self.fetching.remove(item_id);
        match result {
            Err(_) => {
                self.cooling.insert(item_id.to_owned());
            }
            Ok(text) => {
                if let Some(asked) = asked {
                    self.tried.insert(item_id.to_owned(), asked);
                }
                self.set_locked(text.content_locked);
                if !text.content_locked && self.set_text(item_id, text.revision, &text.text, false, text.truncated) {
                    step.change.touched.push(item_id.to_owned());
                }
            }
        }
        step.reads = self.pump();
        step
    }

    /// The vault locked or unlocked. An unlock lets every message be read again.
    pub(super) fn set_locked(&mut self, locked: bool) {
        if self.locked && !locked {
            self.tried.clear();
            self.cooling.clear();
        }
        self.locked = locked;
    }

    /// Keeps a text only when it is not older than the one held. The same text that was only streaming becomes the
    /// durable one, whose annotations belong to it.
    pub(super) fn set_text(&mut self, id: &str, revision: u64, body: &str, delta: bool, truncated: bool) -> bool {
        if let Some(held) = self.texts.get_mut(id) {
            if held.revision > revision {
                return false;
            }
            if held.revision == revision && &*held.body == body {
                let settles = held.delta && !delta;
                held.delta = held.delta && delta;
                return settles;
            }
        }
        let rec = TextRec { revision, body: body.into(), delta, truncated };
        self.text_bytes += rec.body.len();
        if let Some(old) = self.texts.insert(id.to_owned(), rec) {
            self.text_bytes -= old.body.len();
        }
        if self.text_bytes > self.budget() {
            self.evict();
        }
        true
    }

    pub(super) fn drop_text(&mut self, id: &str) {
        if let Some(old) = self.texts.remove(id) {
            self.text_bytes -= old.body.len();
        }
        self.tried.remove(id);
    }

    /// Drops the texts farthest from the view until three quarters of the budget is held. Those near the view stay.
    fn evict(&mut self) {
        let near = self.near();
        let center = near.start + (near.end - near.start) / 2;
        let mut at: HashMap<&str, usize> = HashMap::new();
        for (ix, row) in self.rows.iter().enumerate() {
            for id in names(row) {
                let d = if near.contains(&ix) { 0 } else { ix.abs_diff(center) };
                at.entry(id).and_modify(|best| *best = (*best).min(d)).or_insert(d);
            }
        }
        let mut order: Vec<(usize, String)> =
            self.texts.keys().map(|id| (at.get(id.as_str()).copied().unwrap_or(usize::MAX), id.clone())).collect();
        order.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.0));
        let goal = self.budget() / 4 * 3;
        for (distance, id) in order {
            if self.text_bytes <= goal || distance == 0 {
                break;
            }
            self.drop_text(&id);
        }
    }

    pub(super) fn entry_texts(&mut self, entries: Vec<Entry>) -> Vec<String> {
        let mut touched = Vec::new();
        for entry in entries {
            let message = matches!(entry.kind, TranscriptKind::UserMessage | TranscriptKind::AssistantMessage);
            let (text, cut) = (&entry.view.text, entry.view.truncated);
            if message && !entry.content_locked && self.set_text(&entry.item_id, entry.revision, text, false, cut) {
                touched.push(entry.item_id);
            }
        }
        touched
    }

    /// A delta changes the text of an item the state holds. An item no list names yet asks for the tail, once, and its
    /// latest delta waits for the item.
    pub(super) fn deltas(&mut self, deltas: Vec<Delta>) -> Vec<String> {
        let mut touched = Vec::new();
        for delta in deltas {
            let held = self.items.contains_key(&delta.item_id) || self.texts.contains_key(&delta.item_id);
            if !held {
                if self.stash.len() < MAX_STASH || self.stash.contains_key(&delta.item_id) {
                    self.stash.insert(delta.item_id.clone(), delta.clone());
                }
                if self.asked.insert(delta.item_id) {
                    self.want_tail = true;
                }
                continue;
            }
            if self.apply_delta(&delta) {
                touched.push(delta.item_id);
            }
        }
        touched
    }

    fn apply_delta(&mut self, delta: &Delta) -> bool {
        let message = matches!(delta.kind, TranscriptKind::UserMessage | TranscriptKind::AssistantMessage | TranscriptKind::Unspecified);
        message && self.set_text(&delta.item_id, delta.base_revision, &delta.text, true, delta.truncated)
    }

    /// Applies the deltas that waited for an item a window has now named.
    pub(super) fn apply_stash(&mut self, touched: &mut Vec<String>) {
        if self.stash.is_empty() {
            return;
        }
        let ready: Vec<String> = self.stash.keys().filter(|id| self.items.contains_key(*id)).cloned().collect();
        for id in ready {
            if let Some(delta) = self.stash.remove(&id) {
                if self.apply_delta(&delta) && !touched.contains(&id) {
                    touched.push(id);
                }
            }
        }
    }
}

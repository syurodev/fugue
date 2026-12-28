//! The text of messages in `RowsState` (FUG-410): what a rows window, an item event, a snapshot, a delta or a read
//! sets, and how much text is held. A window carries the bounded text of each message next to its presentation, so
//! a message is drawn without a read. `TranscriptItem` is read only for a "Show more" (the whole text of a message
//! the host cut) and for the text a window left out (over its budget, or dropped here from far off the view), and
//! then only for rows near the view.

use fugue_hostlink::pb::transcript::transcript_row_spec::Detail;
use fugue_hostlink::pb::transcript::{TranscriptMessageText, TranscriptRowItem};

use super::*;

/// The bytes of message text held before the ones far from the view are dropped (they are read again when seen).
const TEXT_BUDGET: usize = 32 * 1024 * 1024;
/// The deltas kept for items no list names yet.
const MAX_STASH: usize = 64;

/// The key of a thought's open state in `RowsState::open`.
fn thought_key(item_id: &str) -> String {
    format!("thought:{item_id}")
}

/// Whether the thought of `item_id` opens and shows its text now: what the user chose, else the host's
/// `open_by_default` (true while it streams). A redacted thought or one with no text never opens.
fn thought_open(items: &HashMap<String, ItemRec>, open: &HashMap<String, bool>, item_id: &str) -> bool {
    let Some(Detail::Reasoning(r)) = items.get(item_id).and_then(|item| item.spec.detail.as_ref()) else { return false };
    r.opens && !r.redacted && open.get(&thought_key(item_id)).copied().unwrap_or(r.open_by_default)
}

/// Whether the item is a thought the host redacted: it has no text to hold or draw.
fn thought_redacted(items: &HashMap<String, ItemRec>, item_id: &str) -> bool {
    matches!(items.get(item_id).and_then(|item| item.spec.detail.as_ref()), Some(Detail::Reasoning(r)) if r.redacted)
}

fn thought_redacted_spec(spec: &TranscriptRowSpec) -> bool {
    matches!(&spec.detail, Some(Detail::Reasoning(r)) if r.redacted)
}

impl RowsState {
    /// Whether the item is a thought of a known spec that is closed: its text changes no height.
    fn closed_thought(&self, item_id: &str) -> bool {
        matches!(self.items.get(item_id).and_then(|item| item.spec.detail.as_ref()), Some(Detail::Reasoning(_)))
            && !self.thought_is_open(item_id)
    }

    /// Flips the open state of a key; opening a thought asks again for a text whose read failed.
    pub(super) fn flip(&mut self, key: &str, default: bool) {
        let now = !self.is_open(key, default);
        self.open.insert(key.to_owned(), now);
        if let Some(id) = key.strip_prefix("thought:").filter(|_| now) {
            self.cooling.remove(id);
        }
    }

    /// The key to toggle a thought with (`RowsState::toggle`).
    pub fn thought_toggle_key(item_id: &str) -> String {
        thought_key(item_id)
    }

    /// Whether the thought of this item is open.
    pub fn thought_is_open(&self, item_id: &str) -> bool {
        thought_open(&self.items, &self.open, item_id)
    }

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

    /// The reads of message text: first the messages the user asked to see whole, then the messages near the view
    /// whose text is missing or older than their row (newest first), a few at a time.
    pub(super) fn text_reads(&mut self) -> Vec<Read> {
        let mut out = Vec::new();
        let asked: Vec<String> = self.want_full.iter().cloned().collect();
        for id in asked {
            if self.fetching.len() >= ITEM_READS {
                break;
            }
            if self.fetching.contains_key(&id) {
                continue; // asked again when the read in flight is answered
            }
            self.want_full.remove(&id);
            let Some(item) = self.items.get(&id) else { continue };
            self.fetching.insert(id.clone(), item.revision);
            self.fetching_full.insert(id.clone());
            out.push(Read::Item { item_id: id });
        }
        let near = self.near();
        let (items, open) = (&self.items, &self.open);
        // A thought is read only while it is open, so a closed one costs no read: its text, when the window carried
        // it, is already held, and opening it asks for the rest.
        let wanted = |row: &&TranscriptRowRecord| match row.r#type.as_str() {
            "user" | "assistant" => true,
            "reasoning" => thought_open(items, open, &row.item_id),
            _ => false,
        };
        for row in self.rows[near].iter().rev().filter(wanted) {
            if self.fetching.len() >= ITEM_READS {
                break;
            }
            let Some(item) = self.items.get(&row.item_id) else { continue };
            let held = self.texts.get(&row.item_id).map(|t| t.revision);
            let stale = held.is_none_or(|r| r < item.revision);
            let readable = !item.spec.hidden && item.message.as_ref().is_none_or(|m| !m.locked);
            if item.sequence == 0
                || !stale
                || !readable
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
        let whole = self.fetching_full.remove(item_id);
        match result {
            Err(_) => {
                self.cooling.insert(item_id.to_owned());
            }
            Ok(text) => {
                if let Some(asked) = asked {
                    self.tried.insert(item_id.to_owned(), asked);
                }
                self.set_locked(text.content_locked);
                if !text.content_locked {
                    let whole_text = whole.then(|| text.full()).flatten();
                    let (body, cut, full) = match whole_text {
                        Some(full) => (full.text, full.truncated, true),
                        None => (text.text, text.truncated, false),
                    };
                    if self.set_text(item_id, text.revision, &body, false, cut, full) {
                        step.change.touched.push(item_id.to_owned());
                    }
                }
            }
        }
        step.reads = self.pump();
        step
    }

    /// The vault locked or unlocked. An unlock lets every message be read again.
    pub(crate) fn set_locked(&mut self, locked: bool) {
        if self.locked && !locked {
            self.tried.clear();
            self.cooling.clear();
        }
        if locked {
            // A locked vault holds no text here either: what was held goes, whichever window brought it.
            self.texts.clear();
            self.text_bytes = 0;
            self.clear_details();
            self.clear_images();
            self.task_controls.clear_inflight();
        }
        self.locked = locked;
    }

    /// Keeps a text only when it is not older than the one held. The same text that was only streaming becomes the
    /// durable one, whose annotations belong to it; a whole text is not replaced by its cut at the same revision.
    pub(super) fn set_text(&mut self, id: &str, revision: u64, body: &str, delta: bool, truncated: bool, full: bool) -> bool {
        if let Some(held) = self.texts.get_mut(id) {
            if held.revision > revision || (held.revision == revision && held.full && !full && !delta) {
                return false;
            }
            if held.revision == revision && &*held.body == body {
                let changed = (held.delta && !delta) || (full && !held.full);
                held.delta = held.delta && delta;
                held.full |= full;
                held.truncated = truncated;
                return changed;
            }
        }
        let rec = TextRec { revision, body: body.into(), delta, truncated, full };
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
            let message = matches!(entry.kind, TranscriptKind::UserMessage | TranscriptKind::AssistantMessage | TranscriptKind::Reasoning);
            let (text, cut) = (&entry.view.text, entry.view.truncated);
            if message
                && !entry.content_locked
                && !thought_redacted(&self.items, &entry.item_id)
                && self.set_text(&entry.item_id, entry.revision, text, false, cut, false)
            {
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
            // The text of a closed thought is kept, but its row cannot change height, so nothing is touched.
            if self.apply_delta(&delta) && !self.closed_thought(&delta.item_id) {
                touched.push(delta.item_id);
            }
        }
        touched
    }

    fn apply_delta(&mut self, delta: &Delta) -> bool {
        let message = matches!(
            delta.kind,
            TranscriptKind::UserMessage | TranscriptKind::AssistantMessage | TranscriptKind::Reasoning | TranscriptKind::Unspecified
        );
        message
            && !thought_redacted(&self.items, &delta.item_id)
            && self.set_text(&delta.item_id, delta.base_revision, &delta.text, true, delta.truncated, false)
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

impl RowsState {
    /// Takes the presentation of each item and the text its window carries; an older revision than the one held is
    /// ignored. Returns the ids that changed.
    pub(super) fn merge_items(&mut self, items: Vec<TranscriptRowItem>) -> Vec<String> {
        let mut touched = Vec::new();
        let mut lock = None;
        for item in items {
            let spec = item.spec.unwrap_or_default();
            let mut message = item.message;
            let held_revision = self.items.get(&item.item_id).map(|held| held.revision);
            if held_revision.is_some_and(|held| item.revision < held) {
                continue;
            }
            let mut text_changed = false;
            if let Some(m) = message.as_mut() {
                lock = Some(lock.unwrap_or(false) || m.locked);
                let body = std::mem::take(&mut m.text);
                text_changed = self.window_text(&item.item_id, item.revision, m, &body);
            }
            let rec = ItemRec { sequence: item.sequence, revision: item.revision, spec: Arc::new(spec), message: message.map(Arc::new) };
            if thought_redacted_spec(&rec.spec) {
                // A redacted thought holds no text: what a delta or an entry brought before the spec says so goes.
                text_changed |= self.texts.contains_key(&item.item_id);
                self.drop_text(&item.item_id);
            }
            let unchanged = self.items.get(&item.item_id).is_some_and(|held| {
                held.revision == rec.revision && held.sequence == rec.sequence && held.spec == rec.spec && held.message == rec.message
            });
            if unchanged && !text_changed {
                continue;
            }
            self.asked.remove(&item.item_id);
            touched.push(item.item_id.clone());
            if !unchanged {
                self.task_controls.send_now.saw(&item.item_id, &rec.spec, crate::transcript::now_ms());
                self.items.insert(item.item_id, rec);
            }
        }
        if let Some(locked) = lock {
            self.set_locked(locked);
        }
        self.apply_stash(&mut touched);
        touched
    }

    /// Takes the text of a message from a window. A locked message holds none; one the budget left out is read
    /// later; a streaming text does not replace a delta of the same revision (the delta is the newer).
    fn window_text(&mut self, id: &str, revision: u64, m: &TranscriptMessageText, body: &str) -> bool {
        if m.locked {
            let had = self.texts.contains_key(id);
            self.drop_text(id);
            return had;
        }
        if m.text_deferred || (m.streaming && self.texts.get(id).is_some_and(|held| held.delta && held.revision >= revision)) {
            return false;
        }
        self.set_text(id, revision, body, m.streaming, m.truncated, false)
    }
}

//! The transcript's rows and every transition on them (FUG-409). It holds no GPUI and makes no call: each
//! transition returns the reads the store must send and what changed, so every rule is a plain test.
//!
//! The host projects the rows; this state follows the contract above `TranscriptRowsRequest` in the proto and
//! keeps what the host does not: which groups the user opened, the text of the messages (from item reads, item
//! events and deltas) and the order of reads. One rows read is in flight at a time; a response whose `sequence`
//! is below the last one applied is dropped. A durable event asks for the tail (and for the turn of an older
//! item); a delta changes the text of an item already held, and an item no list names yet asks for one tail
//! read, whatever the number of its deltas.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use fugue_hostlink::pb::transcript::{TranscriptKind, TranscriptRowRecord, TranscriptRowSpec};
use fugue_hostlink::{Delta, Entry, ItemText, Live, RowsRequest, RowsWindow, RpcFailure};

pub use crate::rows_apply::Splice;
use crate::rows_apply::{names, prepend_older, tail_replace, turn_replace};

/// How many message texts are read at once.
const ITEM_READS: usize = 4;

/// One item as the rows present it.
#[derive(Clone, Debug)]
pub struct ItemRec {
    pub sequence: u64,
    pub revision: u64,
    pub spec: Arc<TranscriptRowSpec>,
}

/// The text of a message at a revision. `delta` text is a streaming view: the annotations of the item's spec do
/// not belong to it.
#[derive(Clone, Debug)]
pub struct TextRec {
    pub revision: u64,
    pub body: Arc<str>,
    pub delta: bool,
}

/// A read the store must send now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read {
    Rows { tag: u64, request: RowsRequest },
    Item { item_id: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    NoSession,
    Loading,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Tail,
    Turn(u64),
    Older,
}

/// What a transition changed, for the scroller: rows spliced, rows prepended, the list started over, and the items
/// whose presentation or text changed (their rows must be measured again).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub reset: bool,
    pub prepended: usize,
    pub splice: Option<Splice>,
    pub touched: Vec<String>,
}

/// The result of a transition.
#[derive(Debug, Default)]
pub struct Step {
    pub reads: Vec<Read>,
    pub change: Change,
}

#[derive(Default)]
pub struct RowsState {
    session: Option<String>,
    rows: Vec<TranscriptRowRecord>,
    items: HashMap<String, ItemRec>,
    texts: HashMap<String, TextRec>,
    phase: Option<Phase>,
    has_more: bool,
    next_before: u64,
    /// The start of the newest window: where a tail read starts from.
    window_start: u64,
    applied: u64,
    inflight: Option<(u64, Kind)>,
    next_tag: u64,
    want_tail: bool,
    want_turns: BTreeSet<u64>,
    want_older: bool,
    /// Message reads in flight, with the revision asked for, and the revision each item was last read at.
    fetching: HashMap<String, u64>,
    tried: HashMap<String, u64>,
    /// Item ids whose delta already asked for a tail read.
    asked: HashSet<String>,
    open: HashMap<String, bool>,
    locked: bool,
}

impl RowsState {
    pub fn phase(&self) -> Phase {
        self.phase.unwrap_or(Phase::NoSession)
    }

    pub fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    pub fn rows(&self) -> &[TranscriptRowRecord] {
        &self.rows
    }

    pub fn item(&self, id: &str) -> Option<&ItemRec> {
        self.items.get(id)
    }

    pub fn text(&self, id: &str) -> Option<&TextRec> {
        self.texts.get(id)
    }

    pub fn has_more(&self) -> bool {
        self.has_more
    }

    pub fn locked(&self) -> bool {
        self.locked
    }

    /// Whether a group or fold shows its lines: what the user chose, else the host's `open_by_default`.
    pub fn is_open(&self, key: &str, default: bool) -> bool {
        self.open.get(key).copied().unwrap_or(default)
    }

    pub fn toggle(&mut self, key: &str, default: bool) {
        let now = !self.is_open(key, default);
        self.open.insert(key.to_owned(), now);
    }

    /// Shows another session (or none): everything is dropped and the newest window is asked for.
    pub fn select(&mut self, session: Option<String>) -> Step {
        let phase = if session.is_some() { Phase::Loading } else { Phase::NoSession };
        *self = Self { phase: Some(phase), want_tail: session.is_some(), next_tag: self.next_tag, session, ..Self::default() };
        let mut step = Step::default();
        step.change.reset = true;
        step.reads = self.pump();
        step
    }

    /// The next older window, when the host has one and nothing else is waiting for it.
    pub fn request_older(&mut self) -> Vec<Read> {
        if self.phase() == Phase::Ready && self.has_more {
            self.want_older = true;
        }
        self.pump()
    }

    fn pump(&mut self) -> Vec<Read> {
        let mut reads = Vec::new();
        if self.session.is_some() && self.inflight.is_none() {
            let next = if self.want_tail {
                self.want_tail = false;
                Some((Kind::Tail, if self.window_start == 0 { RowsRequest::newest() } else { RowsRequest::from(self.window_start) }))
            } else if let Some(seq) = self.want_turns.pop_first() {
                Some((Kind::Turn(seq), RowsRequest::turn_of(seq)))
            } else if self.want_older && self.has_more {
                self.want_older = false;
                Some((Kind::Older, RowsRequest::older(self.next_before)))
            } else {
                None
            };
            if let Some((kind, request)) = next {
                self.next_tag += 1;
                self.inflight = Some((self.next_tag, kind));
                reads.push(Read::Rows { tag: self.next_tag, request });
            }
        }
        reads.extend(self.text_reads());
        reads
    }

    /// The messages whose text is missing or older than their row, newest first, a few at a time.
    fn text_reads(&mut self) -> Vec<Read> {
        let mut out = Vec::new();
        for row in self.rows.iter().rev().filter(|row| matches!(row.r#type.as_str(), "user" | "assistant")) {
            if self.fetching.len() >= ITEM_READS {
                break;
            }
            let Some(item) = self.items.get(&row.item_id) else { continue };
            let held = self.texts.get(&row.item_id).map(|t| t.revision);
            let stale = held.is_none_or(|r| r < item.revision);
            if item.sequence == 0
                || !stale
                || self.fetching.contains_key(&row.item_id)
                || self.tried.get(&row.item_id) == Some(&item.revision)
            {
                continue;
            }
            self.fetching.insert(row.item_id.clone(), item.revision);
            out.push(Read::Item { item_id: row.item_id.clone() });
        }
        out
    }

    /// The answer to a rows read.
    pub fn on_window(&mut self, session: &str, tag: u64, result: Result<Box<RowsWindow>, RpcFailure>) -> Step {
        let mut step = Step::default();
        let Some((_, kind)) = self.inflight.filter(|(t, _)| *t == tag && self.session.as_deref() == Some(session)) else {
            return step;
        };
        self.inflight = None;
        match result {
            Err(_) => {
                if self.phase() == Phase::Loading {
                    self.phase = Some(Phase::Failed);
                }
                if kind == Kind::Older {
                    self.has_more = false;
                }
            }
            // A response older than one already applied would put back what a newer one removed.
            Ok(window) if window.sequence < self.applied => {}
            Ok(window) => step.change = self.apply(kind, *window),
        }
        step.reads = self.pump();
        step
    }

    fn apply(&mut self, kind: Kind, window: RowsWindow) -> Change {
        let mut change = Change::default();
        let first = self.phase() != Phase::Ready;
        let held: HashMap<String, u64> = self.items.iter().map(|(id, item)| (id.clone(), item.sequence)).collect();
        let seq_of = |id: &str| held.get(id).copied().unwrap_or(0);
        self.applied = self.applied.max(window.sequence);
        let (start, end) = (window.start_sequence, window.end_sequence);
        let (has_more, next_before) = (window.has_more, window.next_before_sequence);
        change.touched = self.merge_items(window.items);
        match kind {
            Kind::Tail => {
                if first {
                    self.rows = window.rows;
                    change.reset = true;
                    self.has_more = has_more;
                    self.next_before = next_before;
                    self.phase = Some(Phase::Ready);
                } else {
                    change.splice = tail_replace(&mut self.rows, window.rows, start, &seq_of);
                }
                if start > 0 {
                    self.window_start = start;
                }
            }
            Kind::Turn(_) => change.splice = turn_replace(&mut self.rows, window.rows, start, end, &seq_of),
            Kind::Older => {
                change.prepended = prepend_older(&mut self.rows, window.rows);
                self.has_more = has_more;
                self.next_before = next_before;
            }
        }
        self.prune();
        change
    }

    /// Items the rows no longer name are forgotten, so a long session does not keep what scrolled out of use.
    fn prune(&mut self) {
        if self.items.len() < 4 * self.rows.len() + 256 {
            return;
        }
        let named: HashSet<&str> = self.rows.iter().flat_map(names).collect();
        self.items.retain(|id, _| named.contains(id.as_str()));
        self.texts.retain(|id, _| named.contains(id.as_str()));
        self.tried.retain(|id, _| named.contains(id.as_str()));
    }

    /// Takes the presentation of each item; an older revision than the one held is ignored. Returns the ids that changed.
    fn merge_items(&mut self, items: Vec<fugue_hostlink::pb::transcript::TranscriptRowItem>) -> Vec<String> {
        let mut touched = Vec::new();
        for item in items {
            let spec = item.spec.unwrap_or_default();
            let rec = ItemRec { sequence: item.sequence, revision: item.revision, spec: Arc::new(spec) };
            if let Some(held) = self.items.get(&item.item_id) {
                if rec.revision < held.revision {
                    continue;
                }
                if held.revision == rec.revision && held.sequence == rec.sequence && held.spec == rec.spec {
                    continue;
                }
            }
            self.asked.remove(&item.item_id);
            touched.push(item.item_id.clone());
            self.items.insert(item.item_id, rec);
        }
        touched
    }

    /// The text of a message read by `TranscriptItem`.
    pub fn on_item(&mut self, session: &str, item_id: &str, result: Result<ItemText, RpcFailure>) -> Step {
        let mut step = Step::default();
        if self.session.as_deref() != Some(session) {
            return step;
        }
        if let Some(asked) = self.fetching.remove(item_id) {
            self.tried.insert(item_id.to_owned(), asked);
        }
        if let Ok(text) = result {
            if text.content_locked {
                self.locked = true;
            } else if self.set_text(item_id, text.revision, &text.text, false) {
                step.change.touched.push(item_id.to_owned());
            }
        }
        step.reads = self.pump();
        step
    }

    /// Keeps a text only when it is not older than the one held.
    fn set_text(&mut self, id: &str, revision: u64, body: &str, delta: bool) -> bool {
        if self.texts.get(id).is_some_and(|held| held.revision > revision || (held.revision == revision && &*held.body == body)) {
            return false;
        }
        self.texts.insert(id.to_owned(), TextRec { revision, body: body.into(), delta });
        true
    }

    /// A change from `transcript:<id>` or `transcript-delta:<id>`.
    pub fn on_live(&mut self, session: &str, live: Live) -> Step {
        let mut step = Step::default();
        if self.session.as_deref() != Some(session) {
            return step;
        }
        match live {
            Live::Snapshot { entries, content_locked } => {
                self.locked = content_locked;
                step.change.touched = self.entry_texts(entries);
                self.want_tail = true;
            }
            Live::Item(entry) => {
                let sequence = entry.sequence;
                step.change.touched = self.entry_texts(vec![*entry]);
                // An item of an older turn changes that turn's rows; the newest turn is read too.
                if sequence > 0 && self.window_start > 0 && sequence < self.window_start {
                    self.want_turns.insert(sequence);
                }
                self.want_tail = true;
            }
            Live::State | Live::Resync => self.want_tail = true,
            Live::Deltas(deltas) => step.change.touched = self.deltas(deltas),
        }
        step.reads = self.pump();
        step
    }

    fn entry_texts(&mut self, entries: Vec<Entry>) -> Vec<String> {
        let mut touched = Vec::new();
        for entry in entries {
            let message = matches!(entry.kind, TranscriptKind::UserMessage | TranscriptKind::AssistantMessage);
            if message && !entry.content_locked && self.set_text(&entry.item_id, entry.revision, &entry.view.text, false) {
                touched.push(entry.item_id);
            }
        }
        touched
    }

    /// A delta changes the text of an item the state holds. An item no list names yet asks for the tail, once.
    fn deltas(&mut self, deltas: Vec<Delta>) -> Vec<String> {
        let mut touched = Vec::new();
        for delta in deltas {
            let held = self.items.contains_key(&delta.item_id) || self.texts.contains_key(&delta.item_id);
            if !held {
                if self.asked.insert(delta.item_id) {
                    self.want_tail = true;
                }
                continue;
            }
            let message =
                matches!(delta.kind, TranscriptKind::UserMessage | TranscriptKind::AssistantMessage | TranscriptKind::Unspecified);
            if message && self.set_text(&delta.item_id, delta.base_revision, &delta.text, true) {
                touched.push(delta.item_id);
            }
        }
        touched
    }

    /// The indexes of the rows that draw any of these items.
    pub fn rows_naming(&self, ids: &[String]) -> Vec<usize> {
        let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        self.rows.iter().enumerate().filter(|(_, row)| names(row).iter().any(|id| wanted.contains(id))).map(|(ix, _)| ix).collect()
    }
}

#[cfg(test)]
#[path = "rows_model_tests.rs"]
mod tests;

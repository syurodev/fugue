//! The transcript's rows and every transition on them (FUG-409). It holds no GPUI and makes no call: each
//! transition returns the reads the store must send and what changed, so every rule is a plain test.
//!
//! The host projects the rows; this state follows the contract above `TranscriptRowsRequest` in the proto and
//! keeps what the host does not: which groups the user opened, the text of the messages (from the windows, deltas
//! and events, and the reads of `rows_text.rs`) and the order of reads. One rows read is in flight at a time; a response whose `sequence`
//! is below the last one applied is dropped. A durable event asks for the tail (and for the turn of a held item
//! of an older turn); a delta changes the text of an item already held, and an item no list names yet asks for
//! one tail read, whatever the number of its deltas. A window carries the text of its messages (FUG-410), so the
//! only `TranscriptItem` reads are a "Show more" and the text the host left out of a window, near the rows in view.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use fugue_hostlink::pb::transcript::{TranscriptKind, TranscriptMessageText, TranscriptRowRecord, TranscriptRowSpec};
use fugue_hostlink::{Delta, Entry, ItemText, Live, RowsRequest, RowsWindow, RpcFailure};

pub use crate::rows_apply::Splice;
use crate::rows_apply::{names, prepend_older, tail_replace, turn_replace};

/// Rises across every transcript of the process, so an answer to a read of a pane that was dropped never matches the
/// read of a pane made later for the same session.
fn fresh_tag() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[path = "rows_text.rs"]
mod text;

/// How many message texts are read at once.
const ITEM_READS: usize = 4;
/// The rows whose message text is read: this many before the top row in view, and this many after it (a screen of
/// rows and as many again).
const READ_BEHIND: usize = 30;
const READ_AHEAD: usize = 60;

/// One item as the rows present it.
#[derive(Clone, Debug)]
pub struct ItemRec {
    pub sequence: u64,
    pub revision: u64,
    pub spec: Arc<TranscriptRowSpec>,
    /// The wording and flags of a message's text (its `text` field is empty: the text is in `RowsState::text`).
    pub message: Option<Arc<TranscriptMessageText>>,
}

/// The text of a message at a revision. `delta` text is a streaming view: the annotations of the item's spec do
/// not belong to it.
#[derive(Clone, Debug)]
pub struct TextRec {
    pub revision: u64,
    pub body: Arc<str>,
    pub delta: bool,
    /// The host or the client cut the text.
    pub truncated: bool,
    /// The whole text of the message was read ("Show more"); `truncated` then says only that the client cut it.
    pub full: bool,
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
    /// The start of the newest window read: items below it sit in older turns.
    window_start: u64,
    /// The sequence of the newest stored item a tail read returned: where the next tail read starts from.
    newest: u64,
    /// The row at the top of the view; `None` until the view says, which reads as the tail.
    top: Option<usize>,
    applied: u64,
    inflight: Option<(u64, Kind)>,
    want_tail: bool,
    want_turns: BTreeSet<u64>,
    want_older: bool,
    /// Message reads in flight, with the revision asked for, and the revision each item was last read at.
    fetching: HashMap<String, u64>,
    /// The messages the user asked to read whole, and those whose read in flight is such a read.
    want_full: BTreeSet<String>,
    fetching_full: HashSet<String>,
    tried: HashMap<String, u64>,
    /// Message reads that failed: not asked again until something happens (an event, a move of the view).
    cooling: HashSet<String>,
    /// The items a snapshot named before the first window came, checked once it has: `(id, sequence, revision)`.
    snap: Vec<(String, u64, u64)>,
    /// The latest delta of an item no list names yet, applied when one does.
    stash: HashMap<String, Delta>,
    /// The bytes of `texts`, and the bytes it may hold (0 is the default).
    text_bytes: usize,
    budget: usize,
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

    /// Flips a group, fold or thought. Opening a thought may need its text read, so the reads are returned.
    pub fn toggle(&mut self, key: &str, default: bool) -> Vec<Read> {
        let now = !self.is_open(key, default);
        self.open.insert(key.to_owned(), now);
        self.pump()
    }

    /// Shows another session (or none): everything is dropped and the newest window is asked for.
    pub fn select(&mut self, session: Option<String>) -> Step {
        let phase = if session.is_some() { Phase::Loading } else { Phase::NoSession };
        let budget = self.budget;
        *self = Self { phase: Some(phase), want_tail: session.is_some(), budget, session, ..Self::default() };
        let mut step = Step::default();
        step.change.reset = true;
        step.reads = self.pump();
        step
    }

    /// Asks for the newest window again after the first read failed.
    pub fn retry(&mut self) -> Vec<Read> {
        if self.phase() == Phase::Failed {
            self.phase = Some(Phase::Loading);
            self.want_tail = true;
        }
        self.pump()
    }

    /// The next older window, when the host has one and nothing else is waiting for it.
    pub fn request_older(&mut self) -> Vec<Read> {
        if self.phase() == Phase::Ready && self.has_more {
            self.want_older = true;
        }
        self.pump()
    }

    /// The view shows `top` as its first row: message text is read around it, and a row within `near_top` of the
    /// oldest asks for the next older window. Nothing is returned when there is nothing to ask.
    pub fn viewport(&mut self, top: usize, near_top: usize) -> Vec<Read> {
        self.top = Some(top);
        self.cooling.clear();
        if top < near_top {
            return self.request_older();
        }
        self.pump()
    }

    /// The user asks for the whole text of a message the window cut.
    pub fn show_more(&mut self, id: &str) -> Vec<Read> {
        if self.items.contains_key(id) {
            self.want_full.insert(id.to_owned());
        }
        self.pump()
    }

    /// The rows whose message text is wanted now.
    fn near(&self) -> std::ops::Range<usize> {
        let len = self.rows.len();
        let top = self.top.unwrap_or(len).min(len);
        top.saturating_sub(READ_BEHIND)..(top + READ_AHEAD).min(len)
    }

    fn pump(&mut self) -> Vec<Read> {
        let mut reads = Vec::new();
        if self.session.is_some() && self.inflight.is_none() {
            let next = if self.want_tail {
                self.want_tail = false;
                Some((Kind::Tail, if self.newest == 0 { RowsRequest::newest() } else { RowsRequest::from(self.newest) }))
            } else if let Some(seq) = self.want_turns.pop_first() {
                Some((Kind::Turn(seq), RowsRequest::turn_of(seq)))
            } else if self.want_older && self.has_more {
                self.want_older = false;
                Some((Kind::Older, RowsRequest::older(self.next_before)))
            } else {
                None
            };
            if let Some((kind, request)) = next {
                let tag = fresh_tag();
                self.inflight = Some((tag, kind));
                reads.push(Read::Rows { tag, request });
            }
        }
        reads.extend(self.text_reads());
        reads
    }

    /// The answer to a rows read.
    pub fn on_window(&mut self, session: &str, tag: u64, result: Result<Box<RowsWindow>, RpcFailure>) -> Step {
        let mut step = Step::default();
        let Some((_, kind)) = self.inflight.filter(|(t, _)| *t == tag && self.session.as_deref() == Some(session)) else {
            return step;
        };
        self.inflight = None;
        match result {
            // A failed older page keeps `has_more`: the next move of the view asks again.
            Err(_) => {
                if self.phase() == Phase::Loading {
                    self.phase = Some(Phase::Failed);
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
                self.newest = self.newest.max(end);
                let snap = std::mem::take(&mut self.snap);
                if first && self.behind(&snap) {
                    self.want_tail = true;
                }
            }
            Kind::Turn(_) => change.splice = turn_replace(&mut self.rows, window.rows, start, end, &seq_of),
            Kind::Older => {
                change.prepended = prepend_older(&mut self.rows, window.rows);
                self.top = self.top.map(|top| top + change.prepended);
                self.has_more = has_more;
                self.next_before = next_before;
            }
        }
        self.prune();
        change
    }

    /// Whether any of these `(id, sequence, revision)` is newer than what the windows read hold.
    fn behind(&self, seen: &[(String, u64, u64)]) -> bool {
        seen.iter().any(|(id, sequence, revision)| {
            *sequence > self.newest || (*sequence >= self.window_start && self.items.get(id).is_none_or(|item| item.revision < *revision))
        })
    }

    /// Items the rows no longer name are forgotten, so a long session does not keep what scrolled out of use.
    fn prune(&mut self) {
        if self.items.len() < 4 * self.rows.len() + 256 {
            return;
        }
        let named: HashSet<&str> = self.rows.iter().flat_map(names).collect();
        self.items.retain(|id, _| named.contains(id.as_str()));
        self.tried.retain(|id, _| named.contains(id.as_str()));
        let dropped: Vec<String> = self.texts.keys().filter(|id| !named.contains(id.as_str())).cloned().collect();
        for id in dropped {
            self.drop_text(&id);
        }
    }

    /// A change from `transcript:<id>` or `transcript-delta:<id>`.
    pub fn on_live(&mut self, session: &str, live: Live) -> Step {
        let mut step = Step::default();
        if self.session.as_deref() != Some(session) {
            return step;
        }
        self.cooling.clear();
        match live {
            Live::Snapshot { entries, content_locked } => {
                self.set_locked(content_locked);
                self.tried.clear();
                let seen: Vec<(String, u64, u64)> =
                    entries.iter().filter(|e| e.sequence > 0).map(|e| (e.item_id.clone(), e.sequence, e.revision)).collect();
                step.change.touched = self.entry_texts(entries);
                if self.phase() == Phase::Ready {
                    self.want_tail |= self.behind(&seen);
                } else {
                    // The first read is on its way: it holds what the snapshot names unless it began before it.
                    self.snap = seen;
                }
            }
            Live::Item(entry) => {
                let (sequence, held) = (entry.sequence, self.items.contains_key(&entry.item_id));
                step.change.touched = self.entry_texts(vec![*entry]);
                // A held item of an older turn changes that turn's rows; the newest turn is read too. An item the
                // rows do not hold is not in a turn this list shows.
                if held && sequence > 0 && sequence < self.window_start {
                    self.want_turns.insert(sequence);
                }
                self.want_tail = true;
            }
            Live::State => self.want_tail = true,
            Live::Resync => {
                self.tried.clear();
                self.want_tail = true;
            }
            Live::Deltas { items, content_locked } => {
                if content_locked {
                    self.set_locked(true);
                }
                step.change.touched = self.deltas(items);
            }
        }
        step.reads = self.pump();
        step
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

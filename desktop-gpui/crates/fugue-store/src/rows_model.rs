//! The transcript's rows and every transition on them (FUG-409). Pure state: returns reads to send and what changed.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use fugue_hostlink::pb::transcript::{TranscriptKind, TranscriptMessageText, TranscriptRowRecord, TranscriptRowSpec};
#[cfg(test)]
use fugue_hostlink::Live;
use fugue_hostlink::{Delta, Entry, ItemText, RowsRequest, RowsWindow, RpcFailure};

pub use self::keep::{fold_key, nested_key};
pub use self::retry::Pause;
pub use crate::rows_apply::Splice;
use crate::rows_apply::{names, prepend_older, tail_replace, turn_replace};

/// Rises across every transcript of the process, so an answer to a read of a pane that was dropped never matches the
/// read of a pane made later for the same session.
fn fresh_tag() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[path = "rows_keep.rs"]
mod keep;
#[path = "rows_retry.rs"]
mod retry;
#[path = "rows_live.rs"]
mod rows_live;
#[path = "rows_subagent.rs"]
mod rows_subagent;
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
    Detail { item_id: String, full: bool },
    LocalImage { workspace_id: String, root_name: String, path: String },
    RemoteImage { src: String },
    Attachment { item_id: String, index: u32, read: u64 },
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
    /// Every row held, read again from this sequence after the vault unlocked.
    Held(u64),
}

/// What a transition changed, for the scroller: rows spliced, rows prepended, the list started over, and the items
/// whose presentation or text changed (their rows must be measured again).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub reset: bool,
    pub prepended: usize,
    /// Rows gone from the front, before any of the rest.
    pub dropped: usize,
    pub splice: Option<Splice>,
    pub touched: Vec<String>,
    /// A compaction finished since the session was first read: the context usage is stale (FUG-581).
    pub compacted: bool,
}

/// The result of a transition.
#[derive(Debug, Default)]
pub struct Step {
    pub reads: Vec<Read>,
    pub change: Change,
    /// A pause to wait out before the first read is made again.
    pub pause: Option<Pause>,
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
    /// Finished compactions up to this sequence are not news: the history of the first window, and those seen since.
    compacted_to: u64,
    /// The row at the top of the view; `None` until the view says, which reads as the tail.
    top: Option<usize>,
    applied: u64,
    inflight: Option<(u64, Kind)>,
    first: retry::FirstRead,
    want_tail: bool,
    want_turns: BTreeSet<u64>,
    want_older: bool,
    /// The held rows are to be read again, from this sequence.
    reread: Option<u64>,
    /// Such a read that failed: asked again when an event comes or the view moves, never straight after the answer.
    reread_failed: Option<u64>,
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
    presses: crate::presses::Presses,
    locked: bool,
    pub(super) details: crate::detail_model::DetailCache,
    pub(super) images: crate::image_cache::ImageCache,
    pub(super) task_controls: crate::task_controls::TaskControlsState,
    pub(super) send_now: crate::send_now::SendNowState,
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

    pub(super) fn has_stoppable_task(&self, task_id: &str) -> bool {
        self.items.values().any(|item| item.spec.can_stop && item.spec.task_id == task_id)
    }

    pub fn text(&self, id: &str) -> Option<&TextRec> {
        self.texts.get(id)
    }

    pub fn has_more(&self) -> bool {
        self.has_more
    }

    pub fn next_before_sequence(&self) -> u64 {
        self.next_before
    }

    pub fn locked(&self) -> bool {
        self.locked
    }

    /// When the user last opened or closed `key`.
    pub fn pressed(&self, key: &str) -> Option<crate::Press> {
        self.presses.get(key)
    }

    /// Whether a group or fold shows its lines: what the user chose, else the host's `open_by_default`.
    pub fn is_open(&self, key: &str, default: bool) -> bool {
        self.open.get(key).copied().unwrap_or(default)
    }

    /// Flips a group, fold or thought; opening a thought may need a read, so the reads are returned.
    pub fn toggle(&mut self, key: &str, default: bool) -> Vec<Read> {
        self.presses.press(key, std::time::Instant::now());
        self.flip(key, default);
        self.pump()
    }

    /// Shows another session (or none): everything is dropped and the newest window is asked for.
    pub fn select(&mut self, session: Option<String>) -> Step {
        // The pictures leaving with the session are carried over, so that their textures are released.
        self.clear_remote_images();
        let images = self.images.carried();
        let phase = if session.is_some() { Phase::Loading } else { Phase::NoSession };
        let budget = self.budget;
        let first = self.first.for_another();
        *self = Self { phase: Some(phase), want_tail: session.is_some(), budget, session, images, first, ..Self::default() };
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

    /// The view shows `top` as its first row: message text is read around it, and a row within `near_top` of the
    /// oldest asks for the next older window. Nothing is returned when there is nothing to ask.
    pub fn viewport(&mut self, top: usize, near_top: usize) -> Vec<Read> {
        self.top = Some(top);
        self.cooling.clear();
        self.arm_reread();
        self.pictures_moved();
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

    /// The rows read on its way, for the tests of the timers around it.
    #[cfg(test)]
    pub(crate) fn inflight_tag(&self) -> Option<u64> {
        self.inflight.map(|(tag, _)| tag)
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
            let next = if let Some(from) = self.reread.take() {
                Some((Kind::Held(from), RowsRequest::from(from)))
            } else if self.want_tail && !self.first.holds() {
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
        reads.extend(self.detail_retries());
        reads.extend(self.default_open_detail_reads());
        reads
    }

    /// The answer to a rows read.
    pub fn on_window(&mut self, session: &str, tag: u64, result: Result<Box<RowsWindow>, RpcFailure>) -> Step {
        let mut step = Step::default();
        let Some((_, kind)) = self.inflight.filter(|(t, _)| *t == tag && self.session.as_deref() == Some(session)) else {
            return step;
        };
        self.inflight = None;
        let held_from = if let Kind::Held(from) = kind { Some(from) } else { None };
        match result {
            // A failed older page keeps `has_more`: the next move of the view asks again.
            Err(failure) => {
                self.reread_failed = held_from.or(self.reread_failed);
                if self.phase() == Phase::Loading && !self.repeats_first_read(&failure.code, &mut step) {
                    self.phase = Some(Phase::Failed);
                }
            }
            // A response older than one already applied would put back what a newer one removed.
            Ok(window) if window.sequence < self.applied => self.reread_failed = held_from.or(self.reread_failed),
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
        let compacted = self.passes_compaction(&change.touched);
        if first {
            // Older pages lie below the first window, so a compaction they bring is history too.
            self.compacted_to = self.compacted_to.max(start.saturating_sub(1));
        } else {
            change.compacted = compacted;
        }
        // The host cut the read of the held rows short: the rows older than it gave go from the front, so the view
        // stays on the row it shows. With no held row where it starts, the list starts again.
        let cut = !first && matches!(kind, Kind::Held(from) if start > from);
        let mut whole = first;
        if cut {
            match self.drop_before(window.rows.first()) {
                Some(gone) => (change.dropped, self.has_more, self.next_before) = (gone, has_more, next_before),
                None => whole = true,
            }
        }
        match kind {
            Kind::Tail | Kind::Held(_) => {
                if whole {
                    self.rows = window.rows;
                    change.reset = true;
                    self.has_more = has_more;
                    self.next_before = next_before;
                    self.phase = Some(Phase::Ready);
                } else {
                    change.splice = tail_replace(&mut self.rows, window.rows, start, &seq_of);
                }
                // `window_start` divides the older turns from the newest one: a read of everything held says nothing of it.
                if start > 0 && !matches!(kind, Kind::Held(_)) {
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
        // After a cut nothing above the gap may stay: its turn would be read again and put there.
        if cut {
            self.forget_unnamed();
        } else {
            self.prune();
        }
        change
    }
}

#[cfg(test)]
#[path = "rows_model_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "rows_unlock_tests.rs"]
mod unlock_tests;

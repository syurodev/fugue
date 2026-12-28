//! Live topic handling and pruning helpers extracted from `rows_model.rs`.

use std::collections::HashSet;

use fugue_hostlink::pb::transcript::transcript_row_spec::Detail;
use fugue_hostlink::pb::transcript::TranscriptRowRecord;
use fugue_hostlink::Live;

use crate::rows_apply::names;
use crate::rows_model::{Kind, Phase, RowsState, Step};

impl RowsState {
    /// Whether any of these `(id, sequence, revision)` is newer than what the windows read hold.
    pub(super) fn behind(&self, seen: &[(String, u64, u64)]) -> bool {
        seen.iter().any(|(id, sequence, revision)| {
            *sequence > self.newest || (*sequence >= self.window_start && self.items.get(id).is_none_or(|item| item.revision < *revision))
        })
    }

    /// Moves the compaction mark over the finished compactions among `ids`; true when one was past it. An item keeps
    /// its sequence when it is revised, so the summary added later or the same row read again does not count twice,
    /// which a count over the held window could not tell. A running or failed compaction frees nothing.
    pub(super) fn passes_compaction(&mut self, ids: &[String]) -> bool {
        let done = ids
            .iter()
            .filter_map(|id| self.items.get(id))
            .filter(|item| matches!(&item.spec.detail, Some(Detail::Compacted(c)) if c.phase == "done"));
        let newest = done.map(|item| item.sequence).max().unwrap_or(0);
        let passed = newest > self.compacted_to;
        self.compacted_to = self.compacted_to.max(newest);
        passed
    }

    /// Items the rows no longer name are forgotten, so a long session does not keep what scrolled out of use.
    pub(super) fn prune(&mut self) {
        if self.items.len() >= 4 * self.rows.len() + 256 {
            self.forget_unnamed();
        }
    }

    /// Forgets every item, and what is kept for it, that no row names.
    pub(super) fn forget_unnamed(&mut self) {
        let named: HashSet<&str> = self.rows.iter().flat_map(names).collect();
        self.items.retain(|id, _| named.contains(id.as_str()));
        self.tried.retain(|id, _| named.contains(id.as_str()));
        let dropped: Vec<String> = self.texts.keys().filter(|id| !named.contains(id.as_str())).cloned().collect();
        for id in dropped {
            self.drop_text(&id);
        }
    }

    /// Reads again the turns of the held SendMessage rows that show the state of `run`, or of any run when `None`
    /// (FUG-592). A tail read starts at the newest turn, so it does not cover the older turns a first page holds. Item
    /// events and resyncs are not delta frames, and the items held are bounded.
    fn queue_resumed(&mut self, run: Option<&str>) {
        let names_run = |id: &str| !id.is_empty() && run.is_none_or(|run| run == id);
        let turns = self.items.values().filter(|held| held.sequence > 0 && names_run(&held.spec.resumed_run_id));
        self.want_turns.extend(turns.map(|held| held.sequence));
    }

    /// The vault locked or unlocked while this session is shown (FUG-662). What was read while it was locked holds
    /// no text and nothing asks for it again by itself, so an unlock reads the held rows once more. The store tells
    /// the state on every vault update, so a read on its way is not asked twice.
    pub fn vault(&mut self, locked: bool) -> Step {
        let mut step = Step::default();
        // A first read the lock stopped is made now; nothing is held back to read again.
        if self.pause_for_vault(locked) {
            self.set_locked(false);
            step.reads = self.pump();
            return step;
        }
        let rereading = matches!(self.inflight, Some((_, Kind::Held(_))));
        if locked {
            // What was asked before this lock would answer for another one.
            (self.reread, self.reread_failed) = (None, None);
            if rereading {
                self.inflight = None;
            }
            return step;
        }
        let held_back = self.locked() || self.items.values().any(|item| item.message.as_ref().is_some_and(|m| m.locked));
        if !held_back || rereading || self.reread.is_some() {
            return step;
        }
        self.set_locked(false);
        // A read still on its way was asked while locked: its answer is no longer wanted.
        self.inflight = None;
        self.reread_failed = None;
        // The host grows the window back to the start of the turn that holds this sequence.
        self.reread = self.items.values().map(|item| item.sequence).filter(|sequence| *sequence > 0).min();
        self.want_tail |= self.reread.is_none() && self.session.is_some();
        step.reads = self.pump();
        step
    }

    /// A failed read of the held rows is to be asked again: something happened.
    pub(super) fn arm_reread(&mut self) {
        if let Some(from) = self.reread_failed.take() {
            self.reread.get_or_insert(from);
        }
    }

    /// Drops the held rows in front of the row `first`; `None` when no held row has its key.
    pub(super) fn drop_before(&mut self, first: Option<&TranscriptRowRecord>) -> Option<usize> {
        let gone = self.rows.iter().position(|row| Some(&row.key) == first.map(|first| &first.key))?;
        self.rows.drain(..gone);
        self.top = self.top.map(|top| top.saturating_sub(gone));
        Some(gone)
    }

    /// A change from `transcript:<id>` or `transcript-delta:<id>`.
    pub fn on_live(&mut self, session: &str, live: Live) -> Step {
        let mut step = Step::default();
        if self.session.as_deref() != Some(session) {
            return step;
        }
        self.cooling.clear();
        self.arm_reread();
        match live {
            Live::Snapshot { entries, content_locked } => {
                self.set_locked(content_locked);
                self.tried.clear();
                let seen: Vec<(String, u64, u64)> =
                    entries.iter().filter(|e| e.sequence > 0).map(|e| (e.item_id.clone(), e.sequence, e.revision)).collect();
                step.change.touched = self.entry_texts(entries);
                if self.phase() == Phase::Ready {
                    self.queue_resumed(None);
                    self.want_tail |= self.behind(&seen);
                } else {
                    // The first read is on its way: it holds what the snapshot names unless it began before it.
                    self.snap = seen;
                }
            }
            Live::Item(entry) => {
                let (sequence, held) = (entry.sequence, self.items.contains_key(&entry.item_id));
                self.queue_resumed(Some(&entry.item_id));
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
                self.queue_resumed(None);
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

    /// The items of the rows that may be drawn now: those around the top of the view, with room to spare on both
    /// sides.
    pub(crate) fn items_around_view(&self) -> HashSet<String> {
        let len = self.rows.len();
        let top = self.top.unwrap_or(len.saturating_sub(40)).min(len);
        let rows = &self.rows[top.saturating_sub(20)..(top + 50).min(len)];
        rows.iter().flat_map(names).map(str::to_owned).collect()
    }

    /// The indexes of the rows that draw any of these items.
    pub fn rows_naming(&self, ids: &[String]) -> Vec<usize> {
        let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        self.rows.iter().enumerate().filter(|(_, row)| names(row).iter().any(|id| wanted.contains(id))).map(|(ix, _)| ix).collect()
    }
}

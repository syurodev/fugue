//! Live topic handling and pruning helpers extracted from `rows_model.rs`.

use std::collections::HashSet;

use fugue_hostlink::Live;

use crate::rows_apply::names;
use crate::rows_model::{Phase, RowsState, Step};

impl RowsState {
    /// Whether any of these `(id, sequence, revision)` is newer than what the windows read hold.
    pub(super) fn behind(&self, seen: &[(String, u64, u64)]) -> bool {
        seen.iter().any(|(id, sequence, revision)| {
            *sequence > self.newest || (*sequence >= self.window_start && self.items.get(id).is_none_or(|item| item.revision < *revision))
        })
    }

    /// Items the rows no longer name are forgotten, so a long session does not keep what scrolled out of use.
    pub(super) fn prune(&mut self) {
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
                // A SendMessage row of an older turn names this run and shows its state (FUG-592): its turn is read
                // again. Item events are not delta frames, and the items held are bounded.
                let resumed_elsewhere: Vec<u64> = self
                    .items
                    .values()
                    .filter(|held| held.spec.resumed_run_id == entry.item_id && held.sequence < self.window_start)
                    .map(|held| held.sequence)
                    .collect();
                step.change.touched = self.entry_texts(vec![*entry]);
                // A held item of an older turn changes that turn's rows; the newest turn is read too. An item the
                // rows do not hold is not in a turn this list shows.
                if held && sequence > 0 && sequence < self.window_start {
                    self.want_turns.insert(sequence);
                }
                self.want_turns.extend(resumed_elsewhere);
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

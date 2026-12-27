//! A subagent run's rows in the same state (FUG-555): its pages come from their own read, not from the tail and
//! turn reads of a session.

use fugue_hostlink::pb::transcript::TranscriptRowRecord;

use crate::rows_apply::prepend_older;
use crate::rows_model::{Change, Phase, Read, RowsState};

impl RowsState {
    /// Populates or prepends a page of subagent transcript rows (FUG-555).
    pub fn apply_subagent_page(
        &mut self,
        session_id: &str,
        rows: Vec<TranscriptRowRecord>,
        items: Vec<fugue_hostlink::pb::transcript::TranscriptRowItem>,
        has_more: bool,
        next_before_sequence: u64,
        prepend: bool,
    ) -> Change {
        let mut change = Change::default();
        self.session = Some(session_id.to_owned());
        self.phase = Some(Phase::Ready);
        change.touched = self.merge_items(items);
        if prepend {
            change.prepended = prepend_older(&mut self.rows, rows);
            self.top = self.top.map(|top| top + change.prepended);
        } else {
            self.rows = rows;
            change.reset = true;
        }
        self.has_more = has_more;
        self.next_before = next_before_sequence;
        change
    }

    /// The reads the run's rows want now. Its pages have their own read, so no rows read is among them.
    pub(crate) fn follow_reads(&mut self) -> Vec<Read> {
        self.pump()
    }

    /// Clears rows and items when a subagent run is closed or the vault locks.
    pub fn clear_subagent(&mut self, locked: bool) {
        self.rows.clear();
        self.items.clear();
        self.texts.clear();
        self.text_bytes = 0;
        // A run opened again reads its messages' texts again.
        self.fetching.clear();
        self.fetching_full.clear();
        self.want_full.clear();
        self.tried.clear();
        self.cooling.clear();
        // A detail or an image of a run that is left is read again: a running tool's output has moved on since, and
        // neither is held for rows no list shows.
        self.clear_details();
        self.clear_images();
        self.has_more = false;
        self.next_before = 0;
        self.set_locked(locked);
    }
}

//! A subagent run's rows in the same state (FUG-555): its pages come from their own read, not from the tail and
//! turn reads of a session.

use fugue_hostlink::pb::transcript::TranscriptRowRecord;

use crate::rows_apply::prepend_older;
use crate::rows_model::{Change, Phase, RowsState};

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

    /// Clears rows and items when a subagent run is closed or the vault locks.
    pub fn clear_subagent(&mut self, locked: bool) {
        self.rows.clear();
        self.items.clear();
        self.texts.clear();
        self.text_bytes = 0;
        self.has_more = false;
        self.next_before = 0;
        self.set_locked(locked);
    }
}

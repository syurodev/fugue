//! The messages that wait for the vendor. A window that reaches the tail draws them after everything else, what streams
//! included, and no other window draws them: their stored place is not yet theirs.

use std::sync::PoisonError;

use fugue_transcript::{turn_that_runs, RowItem};
use fugue_vendorstore::StoredItem;

use super::Transcripts;

impl Transcripts {
    /// Which stored messages of `session` the vendor has not taken yet, oldest first. Said before the first of them
    /// is stored, so that no read places it elsewhere.
    pub(crate) fn set_waiting(&self, session: &str, ids: Vec<String>) {
        if let Some(live) = self.live_of(session) {
            *live.waiting.lock().unwrap_or_else(PoisonError::into_inner) = ids;
        }
    }
}

/// Takes the `waiting` messages out of their stored places and draws `rows`, theirs, at the end; a
/// window that does not reach the tail is given no rows.
pub(super) fn draw_waiting(items: &mut Vec<RowItem>, waiting: &[StoredItem], rows: Vec<RowItem>) {
    items.retain(|item| !waiting.iter().any(|message| message.id == item.id));
    // They are drawn as of the turn that runs, which need not be that of the last item.
    let mut running: Option<String> = None;
    for mut row in rows {
        // Sequence 0, as what streams: a client drops it with the tail and takes it from the next answer.
        row.sequence = 0;
        if running.is_none() {
            running = turn_that_runs(items).map(str::to_owned);
        }
        if let Some(turn) = &running {
            row.turn_id.clone_from(turn);
        }
        items.push(row);
    }
}

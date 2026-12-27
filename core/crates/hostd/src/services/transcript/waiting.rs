//! The messages that wait for the vendor. A window that reaches the tail draws them after everything else, what streams
//! included, and no other window draws them: their stored place is not yet theirs.

use std::sync::PoisonError;

use fugue_platform::errcode::Error;
use fugue_transcript::{turn_that_runs, RowItem, MESSAGE_WAITING};
use fugue_vendorstore::{refusal_of, Refusal};

use super::Transcripts;

impl Transcripts {
    /// Which stored messages of `session` the vendor has not taken yet, oldest first. Said before the first of them
    /// is stored, so that no read places it elsewhere.
    pub(crate) fn set_waiting(&self, session: &str, ids: Vec<String>) {
        if let Some(live) = self.live_of(session) {
            *live.waiting.lock().unwrap_or_else(PoisonError::into_inner) = ids;
        }
    }

    pub(super) async fn draw_waiting(&self, session: &str, items: &mut Vec<RowItem>, at_tail: bool, locked: bool) -> Result<(), Error> {
        let Some(live) = self.live_of(session) else { return Ok(()) };
        let ids = live.waiting.lock().unwrap_or_else(PoisonError::into_inner).clone();
        // They are drawn as of the turn that runs, which need not be that of the last item.
        let mut running: Option<String> = None;
        for id in ids {
            let stored = match self.store.stored_item(session, &id).await {
                Ok(stored) if stored.metadata.status == MESSAGE_WAITING => stored,
                Ok(_) => continue,
                Err(err) if refusal_of(&err) == Some(Refusal::ItemNotFound) => continue,
                Err(err) => return Err(err),
            };
            items.retain(|item| item.id != id);
            if !at_tail {
                continue;
            }
            for mut row in self.row_items(session, &[stored], locked).await? {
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
        Ok(())
    }
}

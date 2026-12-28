//! A message steered into a turn, from when the vendor was handed it until it says what became of it. It is stored at
//! once, as waiting, so that it is seen and not lost, and moved to its place when the vendor names it (ADR 0018).

use fugue_transcript::{MESSAGE_NOT_DELIVERED, MESSAGE_WAITING};
use fugue_vendor_contract::{SteerReport, MAX_WAITING_STEERS};

use super::actor::{Actor, Fault};
use super::lost::moved_message;
use super::sent::Sent;

/// The messages not yet taken: what the vendor names each by, and the item it is stored as.
#[derive(Default)]
pub(super) struct Waiting(Vec<(String, String)>);

impl Actor {
    /// Whether no further message may be handed to the vendor before it takes one.
    pub(super) fn waits_for_too_many(&self) -> bool {
        self.waiting.0.len() >= MAX_WAITING_STEERS
    }

    /// Stores the message the vendor has been handed; `false` when it got no identity. A vendor that names no token
    /// says nothing later, so the message stands where it is.
    pub(super) async fn hold_message(&mut self, turn: &str, origin: &str, sent: Sent, token: String) -> Result<bool, Fault> {
        let status = if token.is_empty() { "" } else { MESSAGE_WAITING };
        let content = self.keep(sent).await;
        let Some(item) = self.user_message(turn, origin, content, status) else { return Ok(false) };
        if !token.is_empty() {
            self.waiting.0.push((token, item.id.clone()));
            self.note_waiting();
        }
        self.record(item).await.map_err(Fault::handed)?;
        Ok(true)
    }

    fn note_waiting(&self) {
        self.live.hurry.note(&self.waiting.0);
        let ids = self.waiting.0.iter().map(|(_, id)| id.clone()).collect();
        self.host.transcripts.set_waiting(&self.info.id, ids);
    }

    /// Gives a waiting message its place: where the vendor took it, or the end when it never will.
    pub(super) async fn persist_steer(&mut self, report: Option<SteerReport>) -> Result<(), Fault> {
        let Some(report) = report else { return Ok(()) };
        let Some(at) = self.waiting.0.iter().position(|(token, _)| *token == report.token) else { return Ok(()) };
        let (_, id) = self.waiting.0.remove(at);
        let records = self.host.transcripts.records();
        let stored = records.stored_item(&self.info.id, &id).await.map_err(|err| Fault::write("read_message", "", &err))?;
        if stored.metadata.status != MESSAGE_WAITING {
            return Ok(());
        }
        let (turn, status) = match report.taken {
            Some(turn) => {
                self.ensure_vendor_turn(&turn).await?;
                (turn, "")
            }
            None => {
                let turns = records.session_turns(&self.info.id).await.map_err(|err| Fault::write("read_turns", "", &err))?;
                (turns.into_iter().next_back().map_or_else(|| stored.turn_id.clone(), |turn| turn.id), MESSAGE_NOT_DELIVERED)
            }
        };
        self.append(moved_message(stored, turn, status)).await?;
        self.note_waiting();
        Ok(())
    }
}

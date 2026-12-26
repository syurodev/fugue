//! The session's side of a request of its vendor: which turn asks, whether an answer may still
//! reach the vendor, and the journal's record of what the user decided.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{CloseReason, ServerRequest};
use fugue_vendorstore::{Event, Item, ItemMetadata};
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::sync::OwnedMutexGuard;

use super::actor::Actor;
use super::failure::Failed;
use super::line::Line;
use super::live::{Change, Command, Live};
use super::ports::{AnswerGate, Asking, Decided};
use crate::config::LogLevel;

const DECIDED: &str = "ApprovalDecided";
const APPROVAL: &str = "approval";
const BY_USER: &str = "user";

impl AnswerGate for Live {
    fn open(&self, turn_id: &str) -> bool {
        if self.close_requested().is_some() {
            return false;
        }
        let gate = self.gate();
        let stopping = gate.interrupted.as_deref() == Some(turn_id) || gate.withdrawn.iter().any(|marked| marked == turn_id);
        !gate.stop_requested && !stopping
    }

    fn record(&self, turn_id: String, decided: Decided) -> BoxFuture<'_, bool> {
        async move { matches!(self.call(|reply| Command::Decided { turn: turn_id, decided, reply }).await, Some(Ok(()))) }.boxed()
    }

    fn undelivered(&self) {
        // Does nothing when a close was asked for already.
        self.request_close(CloseReason::ActorFailure);
    }

    fn mode_line(&self) -> BoxFuture<'_, OwnedMutexGuard<()>> {
        self.lines.of(Line::Mode).lock_owned().boxed()
    }

    fn record_mode(&self) -> BoxFuture<'_, ()> {
        // A failed record faults the session, which says so itself.
        async move { drop(self.call(|reply| Command::Record { change: Change::Mode, reply }).await) }.boxed()
    }
}

impl Actor {
    /// Takes the vendor's request to the user. The turn is Fugue's running one, else the only
    /// turn open; with neither, the relay refuses.
    pub(super) fn ask(&self, request: ServerRequest) {
        let only = || self.turns.iter().next().filter(|_| self.turns.len() == 1).cloned();
        let turn_id = self.fugue_turn().or_else(only).unwrap_or_default();
        self.host.relay.relay(Asking {
            session_id: self.info.id.clone(),
            workspace_id: self.info.workspace_id.clone(),
            turn_id,
            request,
            session: Arc::clone(&self.live.session),
            gate: Arc::clone(&self.live) as Arc<dyn AnswerGate>,
        });
    }

    /// A decision that cannot be recorded is not delivered, and the session goes on.
    pub(super) async fn record_decision(&mut self, turn: &str, decided: Decided) -> Result<(), Failed> {
        let unrecorded = || Failed::new(Code::Internal, "the approval decision was not recorded");
        self.require_vault()?;
        let id = self.host.ids.new_id().map_err(|_| unrecorded())?;
        let metadata = ItemMetadata {
            request_kind: decided.method,
            decision: decided.decision,
            decider: BY_USER.to_owned(),
            ..ItemMetadata::default()
        };
        let mut event = Event::new(DECIDED);
        event.turn_id = turn.to_owned();
        event.payload = Some(decided.payload);
        event.item =
            Some(Item { metadata, id, turn_id: turn.to_owned(), kind: APPROVAL.to_owned(), revision: 0, content: None, raw: None });
        self.append(event).await.map_err(|_| {
            self.log(LogLevel::Warn, "an approval decision was not recorded");
            unrecorded()
        })
    }
}

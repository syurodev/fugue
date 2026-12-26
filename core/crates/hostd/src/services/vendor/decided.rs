//! The session's side of a request of its vendor: which turn asks, whether an answer may still
//! reach the vendor, and the journal's record of what the user decided.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{Asker, CloseReason, ServerRequest, SubagentAsker};
use fugue_vendorstore::{Event, Item, ItemMetadata};
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::sync::OwnedMutexGuard;

use super::actor::Actor;
use super::failure::Failed;
use super::line::Line;
use super::live::{Change, Command, Live};
use super::ports::{AnswerGate, Asking, Decided, RequestRelay};
use crate::config::LogLevel;

const DECIDED: &str = "ApprovalDecided";
const APPROVAL: &str = "approval";
const BY_USER: &str = "user";
/// What a subagent asks is bound to the subagent, not to a turn: no turn has a name like this.
const SUBAGENT: &str = "subagent:";

impl Live {
    /// The scope under which `asker` asks, open from now until its run ends or a Stop.
    pub(super) fn asked_by(&self, asker: &SubagentAsker) -> String {
        let scope = format!("{SUBAGENT}{}", asker.agent_id);
        self.gate().asking.insert(scope.clone(), asker.turn_id.clone());
        scope
    }

    /// The subagent's run ended: nothing it asked can be answered.
    pub(super) fn agent_ended(&self, agent_id: &str, relay: &dyn RequestRelay) {
        let scope = format!("{SUBAGENT}{agent_id}");
        if self.gate().asking.remove(&scope).is_some() {
            relay.withdraw_turn(&self.session_id, &scope);
        }
    }

    /// A Stop of the session's work takes back what its subagents asked too.
    pub(super) fn drop_subagent_asks(&self, relay: &dyn RequestRelay) {
        let scopes: Vec<String> = self.gate().asking.drain().map(|(scope, _)| scope).collect();
        for scope in scopes {
            relay.withdraw_turn(&self.session_id, &scope);
        }
    }
}

impl AnswerGate for Live {
    fn open(&self, turn_id: &str) -> bool {
        if self.close_requested().is_some() {
            return false;
        }
        let gate = self.gate();
        let stops = |turn: &str| gate.interrupted.as_deref() == Some(turn) || gate.withdrawn.iter().any(|marked| marked == turn);
        let stopping = if turn_id.starts_with(SUBAGENT) {
            // Not of any turn: a turn that runs or ends changes nothing, a Stop under way does.
            if !gate.asking.contains_key(turn_id) {
                return false;
            }
            gate.interrupted.is_some() || gate.turn.as_deref().is_some_and(stops)
        } else {
            stops(turn_id)
        };
        !gate.stop_requested && !stopping
    }

    fn record(&self, turn_id: String, decided: Decided) -> BoxFuture<'_, bool> {
        // A subagent's decision stands in the turn that started it, with its other work.
        let turn = if turn_id.starts_with(SUBAGENT) { self.gate().asking.get(&turn_id).cloned() } else { Some(turn_id) };
        async move {
            let Some(turn) = turn else { return false };
            matches!(self.call(|reply| Command::Decided { turn, decided, reply }).await, Some(Ok(())))
        }
        .boxed()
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
    /// Takes the vendor's request to the user. A subagent's is bound to its run. The lead's is
    /// bound to Fugue's running turn, else the only turn open; with neither, the relay refuses.
    pub(super) fn ask(&self, request: ServerRequest) {
        let only = || self.turns.iter().next().filter(|_| self.turns.len() == 1).cloned();
        let turn_id = match &request.asker {
            Asker::Lead => self.fugue_turn().or_else(only).unwrap_or_default(),
            Asker::Subagent(asker) => self.live.asked_by(asker),
            Asker::UnknownSubagent => String::new(),
        };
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

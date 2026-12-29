//! The session's side of a request of its vendor: which turn asks, whether an answer may still
//! reach the vendor, and the journal's record of what the user decided.

use std::collections::HashMap;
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

/// What the subagents that run may be asked about. A scope stands for one subagent between two ends
/// of its work: after its run ended or a Stop it asks under a new one, so what was asked under the
/// old one stays ended.
#[derive(Default)]
pub(super) struct Scopes {
    /// By the vendor's id of the subagent.
    open: HashMap<String, Scope>,
    opened: u64,
}

struct Scope {
    name: String,
    /// The turn that started the subagent.
    turn: String,
}

impl Scopes {
    fn of(&mut self, asker: &SubagentAsker) -> String {
        let scope = self.open.entry(asker.agent_id.clone()).or_insert_with(|| {
            self.opened += 1;
            Scope { name: format!("{SUBAGENT}{}:{}", asker.agent_id, self.opened), turn: String::new() }
        });
        scope.turn.clone_from(&asker.turn_id);
        scope.name.clone()
    }

    fn turn_of(&self, name: &str) -> Option<&str> {
        self.open.values().find(|scope| scope.name == name).map(|scope| scope.turn.as_str())
    }

    /// Ends every scope: the names of those that were open.
    pub(super) fn take(&mut self) -> Vec<String> {
        self.open.drain().map(|(_, scope)| scope.name).collect()
    }
}

impl Live {
    /// The scope under which `asker` asks.
    pub(super) fn asked_by(&self, asker: &SubagentAsker) -> String {
        self.gate().asks.of(asker)
    }

    /// The subagent's run ended: nothing it asked can be answered.
    pub(super) fn agent_ended(&self, agent_id: &str, relay: &dyn RequestRelay) {
        let ended = self.gate().asks.open.remove(agent_id);
        self.end_scopes(ended.map(|scope| scope.name), relay);
    }

    /// Cancels what was asked under `scopes`, also a request of one that is only now being opened.
    pub(super) fn end_scopes(&self, scopes: impl IntoIterator<Item = String>, relay: &dyn RequestRelay) {
        for scope in scopes {
            relay.cancel_turn(&self.session_id, &scope);
        }
    }
}

impl AnswerGate for Live {
    fn open(&self, turn_id: &str) -> bool {
        if self.close_requested().is_some() {
            return false;
        }
        let gate = self.gate();
        let stops = |turn: &str| {
            let marked = [&gate.interrupted, &gate.own_stopped].into_iter().any(|marked| marked.as_deref() == Some(turn));
            marked || gate.withdrawn.iter().any(|marked| marked == turn)
        };
        let stopping = if turn_id.starts_with(SUBAGENT) {
            // Not of any turn: a turn that runs or ends changes nothing, a Stop under way does.
            if gate.asks.turn_of(turn_id).is_none() {
                return false;
            }
            gate.interrupted.is_some() || gate.own_stopped.is_some() || gate.turn.as_deref().is_some_and(stops)
        } else {
            stops(turn_id)
        };
        !gate.stop_requested && !stopping
    }

    fn record(&self, turn_id: String, decided: Decided) -> BoxFuture<'_, bool> {
        // A subagent's decision stands in the turn that started it, with its other work.
        let turn = if turn_id.starts_with(SUBAGENT) { self.gate().asks.turn_of(&turn_id).map(str::to_owned) } else { Some(turn_id) };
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
    /// Takes the vendor's request to the user. A subagent's is bound to its run. The lead's, and
    /// that of a run the vendor never announced, is bound to Fugue's running turn, else the only
    /// turn open; with neither, the relay refuses.
    pub(super) fn ask(&self, request: ServerRequest) {
        let only = || self.turns.iter().next().filter(|_| self.turns.len() == 1).cloned();
        let turn_id = match &request.asker {
            Asker::Lead | Asker::UnknownSubagent => self.fugue_turn().or_else(only).unwrap_or_default(),
            Asker::Subagent(asker) => self.live.asked_by(asker),
            Asker::EndedSubagent => String::new(),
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

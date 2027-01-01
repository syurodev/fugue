//! The agent's side of a request the user is asked to start: make it or join it, wait for it, read
//! it. And what the host says happened to it.

use std::sync::PoisonError;

use fugue_platform::errcode::{Code as ErrorCode, Error};
use serde_json::{Map, Value as Json};

use crate::action::Effect;
use crate::frame;
use crate::module::At;
use crate::ports::{ActionAudit, Ask, AskedAction, SessionInfo, UiEvent};
use crate::registry::FoundAction;
use crate::reply::{refused, Code, Refusal};
use crate::requests::{Asked, End, RequestState, Wait, Who};
use crate::service::Service;
use crate::text::one_line;
use crate::value::{Draft, Target};
use crate::{MAX_DESCRIPTION_BYTES, REQUEST_TTL};

/// A request as the agent may read it.
pub struct Report {
    pub state: RequestState,
    /// `request_id`, `state`, and what there is of `progress`, `outcome`, `edited`, `truncated`.
    pub body: Map<String, Json>,
    /// Set when the body holds an end: give it to [`Service::heard`] once the answer has left.
    pub heard: Option<Heard>,
}

/// The end that one answer holds.
pub struct Heard {
    id: String,
}

impl Service {
    /// Asks the user to run `action` with this content. It runs nothing. The same ask of a session
    /// joins its request that has not ended, or one whose end the agent never heard; else it makes
    /// one. Answers the id.
    pub async fn request(&self, session_id: &str, action: &str, target: Target, draft: Draft) -> Result<String, Refusal> {
        // Read first: a call outlives its connection, and meanwhile the user may stop the session,
        // or it ends and starts again. Such a call neither makes nor joins a request.
        let call = self.called(session_id);
        let info = self.session_info(session_id).await.map_err(Refusal::Failed)?;
        let registered = self.registry.action(action);
        let name = registered.as_ref().map_or("", |(_, action, _)| action.id);
        let asked = self.make(session_id, &info, call, registered, target, draft).await;
        let result = match &asked {
            Ok((_, true)) => "waiting",
            Ok((_, false)) => "joined",
            Err(Refusal::Rule { code, .. }) => code.as_str(),
            Err(Refusal::Failed(error)) => error.code().as_str(),
        };
        let (session_id, workspace_id) = (session_id.to_string(), info.workspace_id);
        self.ports.audit_action(ActionAudit { session_id, workspace_id, action: name, stage: "made", result });
        asked.map(|(id, _)| id)
    }

    /// The id, and whether it is a new one.
    async fn make(
        &self,
        session_id: &str,
        info: &SessionInfo,
        call: Option<(u64, u64)>,
        registered: Option<FoundAction>,
        target: Target,
        draft: Draft,
    ) -> Result<(String, bool), Refusal> {
        self.admit(session_id, &info.workspace_id)?;
        let (module, action, screen) = registered.ok_or_else(|| refused(Code::UnknownAction))?;
        let key = self.requests.key(action.id, &target, &draft);
        if let Some(id) = self.joined(session_id, call, key)? {
            return Ok((id, false));
        }
        // Before the checks: a lock from here on drops what they read, also when unlocked again.
        let unlock = self.ports.unlock_mark().ok_or_else(|| refused(Code::VaultLocked))?;
        let at = At { screen: screen.id, workspace: &info.workspace_id };
        if let Some(code) = screen.target_refusal(&target) {
            return Err(refused(code));
        }
        let checked = self.prepare(session_id, module.as_ref(), &screen, at, None, &target, &draft).await?;
        let prepared = checked.ok_or_else(|| refused(Code::DeclinedRecently))?;
        let values: Draft = prepared.draft.iter().map(|filled| (filled.field.name.to_string(), filled.value.clone())).collect();
        let effect = module.effect(action.id, &prepared.found.target, &values);
        if effect == Effect::Change && self.ports.planning(session_id).await.map_err(Refusal::Failed)? {
            return Err(refused(Code::PlanMode));
        }
        let described = module.describe(action.id, &prepared.found.target, &values);
        let described = self.ports.mask(&described).await.map_err(Refusal::Failed)?;
        let body = one_line(&described, MAX_DESCRIPTION_BYTES);
        // Nothing is awaited from here on: of two calls at once the second finds the first's
        // request, and the user is asked once. No callback of the owner takes this lock.
        let _asking = self.asking.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(id) = self.joined(session_id, call, key)? {
            return Ok((id, false));
        }
        if self.ports.unlock_mark() != Some(unlock) {
            return Err(refused(Code::VaultLocked));
        }
        let ask = Ask { session_id, workspace_id: &info.workspace_id, label: action.label, body, effect };
        let id = self.ports.ask(ask).map_err(Refusal::Failed)?;
        let opened_by_session = self.opened(&prepared.shown);
        let load = prepared.load();
        let event = UiEvent {
            request_id: id.clone(),
            result_id: String::new(),
            session_id: session_id.to_string(),
            session_label: info.label.clone(),
            screen: screen.id,
            title: screen.title,
            target: prepared.found.target,
            view: None,
            load,
            opened_by_session,
            expires_at: self.clock.now() + REQUEST_TTL,
            draft: prepared.draft,
            action: Some(AskedAction::of(&action, effect)),
        };
        let who = Who { session: session_id.to_string(), workspace: info.workspace_id.clone(), action };
        let asked = Asked { event: event.clone(), saved: prepared.found.saved };
        let present = || self.called(session_id) == call && self.ports.unlock_mark() == Some(unlock);
        if !self.requests.insert(id.clone(), who, key, asked, present) {
            self.ports.retract(session_id);
            return Err(if self.called(session_id) == call { refused(Code::VaultLocked) } else { ended() });
        }
        // It may have ended before the record was there to be told.
        match self.ports.ending(&id) {
            Some(end) => self.owner_ended(&id, end),
            // A window that watches shows it at once; the card opens it in any other.
            None => drop(self.ports.publish(&info.workspace_id, event, Some(unlock))),
        }
        Ok((id, true))
    }

    /// What a call was made in: the run of its session and the user's stops so far; `None` once
    /// the session ended.
    fn called(&self, session_id: &str) -> Option<(u64, u64)> {
        Some((self.ports.session_run(session_id)?, self.ports.stops(session_id)))
    }

    /// The request this ask belongs to already. An error where there is none and no second may
    /// wait, and where the call no longer holds.
    fn joined(&self, session_id: &str, call: Option<(u64, u64)>, key: u64) -> Result<Option<String>, Refusal> {
        let same = self.requests.same(session_id, key);
        // Asked after the read: what was found is then of this run.
        if call.is_none() || self.called(session_id) != call {
            return Err(ended());
        }
        if same.is_none() && self.requests.count(session_id, RequestState::Waiting) > 0 {
            return Err(refused(Code::AlreadyWaiting));
        }
        Ok(same)
    }

    /// The host says that a request ended without a start: declined, expired or withdrawn. It may
    /// be called under the lock of the owner of requests.
    pub fn owner_ended(&self, request_id: &str, end: End) {
        if let Some(who) = self.requests.end(request_id, end) {
            // Written under the owner's lock: one line for each action that waited, and a session
            // has at most one, so queueing it would buy nothing.
            audit(self.ports.as_ref(), &who, "ended", RequestState::from(end).as_str());
        }
    }

    /// Ready once the request has ended or a newer wait for it began. The caller bounds the time.
    pub fn wait(&self, request_id: &str) -> Wait {
        self.requests.wait(request_id)
    }

    /// The request as it stands, masked and bounded. `None` for one that is not this session's, is
    /// dropped or was made before the host started: none of that says that nothing ran.
    pub async fn report(&self, session_id: &str, request_id: &str) -> Option<Report> {
        if let Some(end) = self.ports.ending(request_id) {
            self.owner_ended(request_id, end);
        }
        let (snapshot, body, masked) = loop {
            let unlock = self.ports.unlock_mark();
            let snapshot = self.requests.snapshot(session_id, request_id)?;
            let (body, masked) = frame::report(self.ports.as_ref(), request_id, &snapshot).await;
            // A lock meanwhile dropped the texts of the record, not those of the copy: read it again.
            if self.ports.unlock_mark() == unlock {
                break (snapshot, body, masked);
            }
        };
        // An end whose texts could not be masked was not told.
        let end = masked && snapshot.state.finished();
        let heard = end.then(|| Heard { id: request_id.to_string() });
        Some(Report { state: snapshot.state, body, heard })
    }

    /// The answer with this end has left for the agent, and it stays heard: a field that changes
    /// later is read by the `request_id`, and the same ask is then a new wish, not answered with an
    /// old "it ran". Nothing proves that the agent got it: this says no more than that the host
    /// still had the call when it answered.
    pub fn heard(&self, end: Heard) {
        self.requests.told(&end.id);
    }

    /// What the app shows for a request that waits, to open its screen. `None` for any other.
    pub fn asked(&self, request_id: &str) -> Option<UiEvent> {
        let (_, _, asked) = self.requests.lookup(request_id)?;
        let mut event = asked?.event;
        event.expires_at = self.clock.now() + REQUEST_TTL;
        Some(event)
    }

    /// The vault locked: every text of every request goes.
    pub fn lock(&self) {
        self.requests.lock();
    }
}

pub(crate) fn audit(ports: &dyn crate::Ports, who: &Who, stage: &'static str, result: &'static str) {
    let (session_id, workspace_id) = (who.session.clone(), who.workspace.clone());
    ports.audit_action(ActionAudit { session_id, workspace_id, action: who.action.id, stage, result });
}

fn ended() -> Refusal {
    Refusal::Failed(Error::new(ErrorCode::FailedPrecondition, "the session of this call ended or was stopped"))
}

/// The error of a start that the request's state refuses.
pub(crate) fn no_longer_waits() -> Error {
    Error::new(ErrorCode::FailedPrecondition, "the request no longer waits")
}

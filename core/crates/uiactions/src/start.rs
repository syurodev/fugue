//! The module's side: the user clicked, the module's service claims the request with what will
//! really run, and reports what came of it through the handle it gets. No client can claim an
//! outcome.

use std::collections::BTreeSet;
use std::sync::Arc;

use fugue_platform::errcode::{Code as ErrorCode, Error};

use crate::action::{Action, Effect, FieldLife, Outcome};
use crate::ask::{audit, no_longer_waits};
use crate::edited::edits;
use crate::ports::Ports;
use crate::requests::{RequestState, Requests, Who};
use crate::service::Service;
use crate::text::kept;
use crate::value::{Draft, Target};
use crate::{MAX_RUNNING, MAX_STEPS};

/// What will really run, as the module's service takes it from the app's call.
pub struct Started<'a> {
    pub action: &'a str,
    /// The workspace the module will run it in.
    pub workspace: &'a str,
    pub target: Target,
    /// Every field of the form that will run, in the kinds [`crate::UiModule::check`] gets them; a
    /// default the user did not touch and that has no saved value is left out, in an entry of a
    /// list too: one that is here is told as a change. A saved value the user cleared is here,
    /// blank. A value that was asked and is not here is told to the agent as removed. No value of a
    /// `user_only` field.
    pub draft: Draft,
    /// The `user_only` fields the user filled.
    pub user_filled: Vec<&'static str>,
}

impl Service {
    /// Claims a request that waits, before anything runs. Only the first claim succeeds. A refused
    /// one leaves the request as it was.
    pub async fn start(&self, request_id: &str, started: Started<'_>) -> Result<Running, Error> {
        let (who, _, asked) = self.requests.lookup(request_id).ok_or_else(|| Error::new(ErrorCode::NotFound, "no such request"))?;
        let asked = asked.ok_or_else(no_longer_waits)?;
        let refuse = |message: &'static str| Err(Error::new(ErrorCode::PermissionDenied, message));
        if started.action != who.action.id || started.workspace != who.workspace {
            return refuse("the request is for another workspace or action");
        }
        let (module, _, screen) = self.registry.action(who.action.id).ok_or_else(no_longer_waits)?;
        // Asked again of what will run: the user can turn a read into a change.
        let effect = module.effect(who.action.id, &started.target, &started.draft);
        if effect == Effect::Change && self.ports.planning(&who.session).await? {
            return refuse("the session is in Plan mode, which changes nothing");
        }
        if self.requests.count(&who.session, RequestState::Running) >= MAX_RUNNING {
            return Err(Error::new(ErrorCode::FailedPrecondition, "too many requests of this session are running"));
        }
        let edited = edits(&screen, &asked.event, &asked.saved, &started.target, &started.draft, &started.user_filled);
        // The owner decides: of two claims, of a claim and a no, one wins.
        self.ports.claim(request_id)?;
        self.requests.start(request_id, edited);
        audit(self.ports.as_ref(), &who, "started", RequestState::Running.as_str());
        let (requests, ports) = (Arc::clone(&self.requests), Arc::clone(&self.ports));
        let (target, draft) = (started.target, started.draft);
        Ok(Running { requests, ports, who, id: request_id.to_string(), target, draft, finished: false })
    }
}

/// A request that runs. Dropped without [`Running::finish`] it ends as `outcome_unknown`, so it is
/// safe to lose anywhere: on an error, a panic or a shutdown.
pub struct Running {
    requests: Arc<Requests>,
    ports: Arc<dyn Ports>,
    who: Who,
    id: String,
    target: Target,
    draft: Draft,
    finished: bool,
}

impl Running {
    /// What the claim was made with, and so what was judged: run this.
    pub fn target(&self) -> &Target {
        &self.target
    }

    /// The fields of [`Started::draft`].
    pub fn draft(&self) -> &Draft {
        &self.draft
    }

    /// One line on how far it is.
    pub fn progress(&self, line: &str) {
        self.requests.progress(&self.id, kept(line.to_string()));
    }

    pub fn finish(mut self, outcome: Outcome) -> Done {
        self.finished = true;
        let result = outcome.result;
        self.requests.finish(&self.id, declared(&self.who.action, outcome));
        audit(self.ports.as_ref(), &self.who, "ended", result);
        Done { requests: Arc::clone(&self.requests), action: Arc::clone(&self.who.action), id: self.id.clone() }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if !self.finished {
            self.requests.lose(&self.id);
            audit(self.ports.as_ref(), &self.who, "ended", RequestState::OutcomeUnknown.as_str());
        }
    }
}

/// A request that is done and may still have a field to change.
pub struct Done {
    requests: Arc<Requests>,
    action: Arc<Action>,
    id: String,
}

impl Done {
    /// Only a field the action declares as [`FieldLife::Changes`].
    pub fn update(&self, name: &str, value: impl Into<String>) {
        let changing = self.action.fields.iter().find(|(field, life)| *field == name && *life == FieldLife::Changes);
        if let Some((name, _)) = changing {
            self.requests.update(&self.id, name, kept(value.into()));
        }
    }
}

/// What is kept of an outcome: the names the action declares and no other, so many steps, and no
/// text past its bound.
fn declared(action: &Action, mut outcome: Outcome) -> Outcome {
    let lost: BTreeSet<usize> = outcome.given_up().take(outcome.items.len().saturating_sub(MAX_STEPS)).collect();
    let mut places = 0..;
    outcome.items.retain(|_| places.next().is_some_and(|at| !lost.contains(&at)));
    outcome.omitted = lost.len();
    outcome.counts.retain(|(name, _)| action.counts.contains(name));
    outcome.fields.retain(|(name, _)| action.fields.iter().any(|(field, _)| field == name));
    outcome.fields.iter_mut().for_each(|(_, value)| *value = kept(std::mem::take(value)));
    for item in &mut outcome.items {
        item.counts.retain(|(name, _)| action.counts.contains(name));
        item.fields.clear();
        item.items.clear();
    }
    let errors = outcome.items.iter_mut().filter_map(|item| item.error.as_mut());
    for (_, message) in errors.chain(outcome.error.as_mut()) {
        *message = kept(std::mem::take(message));
    }
    outcome
}

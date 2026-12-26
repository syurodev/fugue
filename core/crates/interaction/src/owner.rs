//! The requests of one host incarnation: opening them, reading them, expiring them and handing a
//! vendor its answer. Every change happens under one lock, and the events leave under it, so they
//! leave in the order the changes happened.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;

use crate::policy::TagPolicy;
use crate::session::GrantKey;
use crate::types::{Outcome, Resolution, Spec, Ticket};
use crate::{
    spec, MAX_PENDING_NATIVE_PER_SESSION, MAX_PENDING_PER_HOST, MAX_PENDING_RELAYED_PER_SESSION, MAX_RESOLVED, RESOLVED_RETENTION,
};

/// What the owner tells its sink. The ticket carries no secret value.
#[derive(Debug)]
pub enum Event<'a> {
    Requested(&'a Ticket),
    Resolved(Resolved<'a>),
}

/// The end of one request.
#[derive(Debug)]
pub struct Resolved<'a> {
    pub request_id: &'a str,
    pub outcome: Outcome,
}

type Sink = dyn Fn(Event<'_>) + Send + Sync;
type Unlocked = dyn Fn() -> bool + Send + Sync;

/// The ports of an [`Owner`].
pub struct Config {
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    /// The host incarnation, as the event topic stamps it.
    pub incarnation: String,
    pub tags: Option<Arc<dyn TagPolicy>>,
    /// Whether the vault is unlocked now. While it is not, nothing can be allowed.
    pub vault_unlocked: Box<Unlocked>,
    /// Called under the owner's lock: it may only publish, and must not call the owner back.
    pub events: Box<Sink>,
}

pub(crate) struct Entry {
    pub(crate) ticket: Ticket,
    /// The grant an `allowed_session` answer to this request records, when it may record one.
    pub(crate) grant: Option<GrantKey>,
}

#[derive(Default)]
pub(crate) struct State {
    pub(crate) by_request: HashMap<String, Entry>,
    /// The newest request of an operation id.
    pub(crate) by_operation: HashMap<String, String>,
    pub(crate) grants: HashSet<GrantKey>,
    /// `(session, turn)` of the turns the user stopped, oldest first.
    pub(crate) cancelled_turns: VecDeque<(String, String)>,
    pub(crate) draining: bool,
}

impl State {
    /// Drops a request and, when it is still the operation's newest, the operation.
    pub(crate) fn forget(&mut self, request_id: &str) -> Option<Entry> {
        let entry = self.by_request.remove(request_id)?;
        let operation = &entry.ticket.request.operation_id;
        if self.by_operation.get(operation).is_some_and(|newest| newest == request_id) {
            self.by_operation.remove(operation);
        }
        Some(entry)
    }

    /// Forgets what nothing may use any more: old results, and answers past their deadline.
    fn prune(&mut self, now: SystemTime) {
        let done = |entry: &Entry| {
            entry.ticket.resolution.as_ref().is_some_and(|resolution| {
                let old = now.duration_since(resolution.at).is_ok_and(|age| age >= RESOLVED_RETENTION);
                let spent = !resolution.receipt_id.is_empty() && overdue(&entry.ticket.request, now);
                old || spent
            })
        };
        let mut gone: Vec<String> =
            self.by_request.values().filter(|entry| done(entry)).map(|entry| entry.ticket.request_id.clone()).collect();
        let mut resolved: Vec<(SystemTime, &String)> = self
            .by_request
            .iter()
            .filter(|(_, entry)| !done(entry))
            .filter_map(|(id, entry)| entry.ticket.resolution.as_ref().map(|resolution| (resolution.at, id)))
            .collect();
        if resolved.len() > MAX_RESOLVED {
            resolved.sort_unstable();
            gone.extend(resolved[..resolved.len() - MAX_RESOLVED].iter().map(|(_, id)| (*id).clone()));
        }
        for id in gone {
            self.forget(&id);
        }
    }

    fn pending(&self) -> impl Iterator<Item = &Entry> {
        self.by_request.values().filter(|entry| entry.ticket.resolution.is_none())
    }
}

pub(crate) fn overdue(spec: &Spec, now: SystemTime) -> bool {
    spec.expires_at.is_some_and(|at| now >= at)
}

/// The in-memory owner of the requests, the session grants and the one-use receipts.
pub struct Owner {
    pub(crate) config: Config,
    state: Mutex<State>,
}

impl Owner {
    pub fn new(config: Config) -> Self {
        Self { config, state: Mutex::default() }
    }

    /// The incarnation every ticket carries.
    pub fn incarnation(&self) -> &str {
        &self.config.incarnation
    }

    pub(crate) fn state(&self) -> (MutexGuard<'_, State>, SystemTime) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let now = self.config.clock.now();
        state.prune(now);
        (state, now)
    }

    pub(crate) fn vault_unlocked(&self) -> bool {
        (self.config.vault_unlocked)()
    }

    /// Ends a request that still waits. Does nothing to one that has ended.
    pub(crate) fn resolve(&self, entry: &mut Entry, resolution: Resolution) {
        if entry.ticket.resolution.is_some() {
            return;
        }
        let outcome = resolution.outcome;
        entry.ticket.resolution = Some(resolution);
        (self.config.events)(Event::Resolved(Resolved { request_id: &entry.ticket.request_id, outcome }));
    }

    fn expire(&self, entry: &mut Entry, now: SystemTime) {
        if overdue(&entry.ticket.request, now) {
            self.resolve(entry, Resolution::new(Outcome::Expired, now));
        }
    }

    /// Opens the request of `spec.operation_id`, or reads it back. The flag says whether this call
    /// opened it: only that caller delivers the answer.
    ///
    /// An operation id bound to other content is refused. For a vendor's request the old one dies
    /// with it: the vendor no longer means what the card shows, so its answer may not be used.
    pub fn ensure(&self, spec: Spec) -> Result<(Ticket, bool), Error> {
        spec::validate(&spec, self.config.tags.as_deref())?;
        let (mut state, now) = self.state();
        if let Some(id) = state.by_operation.get(&spec.operation_id).cloned() {
            if let Some(entry) = state.by_request.get_mut(&id) {
                if !entry.ticket.request.same_request(&spec) {
                    if entry.ticket.request.relayed {
                        self.resolve(entry, Resolution::new(Outcome::Cancelled, now));
                        state.forget(&id);
                    }
                    return Err(Error::new(Code::AlreadyExists, "operation ID is already bound to a different request"));
                }
                self.expire(entry, now);
                return Ok((entry.ticket.clone().without_secrets(), false));
            }
        }
        let binding = &spec.binding;
        if state.cancelled_turns.iter().any(|(session, turn)| *session == binding.session_id && *turn == binding.turn_id) {
            let mut ticket = self.ticket(spec, now)?;
            let mut resolution = Resolution::new(Outcome::Cancelled, now);
            resolution.turn_cancelled = true;
            ticket.resolution = Some(resolution);
            return Ok((ticket, true));
        }
        // Overdue ones end first, so that what waits stays bounded with or without the timer.
        state.by_request.values_mut().for_each(|entry| self.expire(entry, now));
        check_limits(&state, &spec)?;
        let grant = (!spec.relayed).then(|| self.grant_key(&spec.binding)).flatten();
        let mut ticket = self.ticket(spec, now)?;
        let immediate = if state.draining {
            Some(Outcome::Cancelled)
        } else if !self.vault_unlocked() {
            Some(Outcome::Unavailable)
        } else if overdue(&ticket.request, now) {
            Some(Outcome::Expired)
        } else {
            let offered = ticket.request.offers.contains(&Outcome::AllowedSession);
            grant.as_ref().filter(|key| offered && state.grants.contains(key)).map(|_| Outcome::AllowedSession)
        };
        let id = ticket.request_id.clone();
        if let Some(outcome) = immediate {
            let mut resolution = Resolution::new(outcome, now);
            if outcome == Outcome::AllowedSession {
                resolution.receipt_id = self.new_id()?;
            }
            ticket.resolution = Some(resolution);
            (self.config.events)(Event::Resolved(Resolved { request_id: &id, outcome }));
        } else {
            (self.config.events)(Event::Requested(&ticket));
        }
        state.by_operation.insert(ticket.request.operation_id.clone(), id.clone());
        state.by_request.insert(id, Entry { ticket: ticket.clone(), grant });
        Ok((ticket, true))
    }

    pub(crate) fn new_id(&self) -> Result<String, Error> {
        self.config.ids.new_id().map_err(|err| Error::wrap(Code::Internal, "generate interaction ID failed", err))
    }

    fn ticket(&self, spec: Spec, now: SystemTime) -> Result<Ticket, Error> {
        Ok(Ticket {
            request_id: self.new_id()?,
            incarnation: self.config.incarnation.clone(),
            request: Arc::new(spec),
            created_at: now,
            resolution: None,
        })
    }

    /// The request as it stands. One past its deadline reads as expired.
    pub fn lookup(&self, request_id: &str) -> Option<Ticket> {
        let (mut state, now) = self.state();
        let entry = state.by_request.get_mut(request_id)?;
        self.expire(entry, now);
        Some(entry.ticket.clone().without_secrets())
    }

    /// The requests that wait for an answer, oldest first. Reading resolves nothing.
    pub fn pending(&self) -> Vec<Ticket> {
        let (state, now) = self.state();
        let mut pending: Vec<Ticket> =
            state.pending().filter(|entry| !overdue(&entry.ticket.request, now)).map(|entry| entry.ticket.clone()).collect();
        drop(state);
        pending.sort_by(|a, b| (a.created_at, &a.request_id).cmp(&(b.created_at, &b.request_id)));
        pending
    }

    /// The nearest deadline of a waiting request, for the one timer that expires them.
    pub fn next_expiry(&self) -> Option<SystemTime> {
        let (state, _) = self.state();
        state.pending().filter_map(|entry| entry.ticket.request.expires_at).min()
    }

    /// Ends the requests past their deadline.
    pub fn expire_due(&self) {
        let (mut state, now) = self.state();
        state.by_request.values_mut().for_each(|entry| self.expire(entry, now));
    }

    /// Hands out how a vendor's request ended, once, and drops its content. It takes the request
    /// id that [`Owner::ensure`] gave, so the answer of another request can never be taken for it.
    /// Fails while the vault is locked, while the request still waits, and after its deadline.
    /// A request that was withdrawn, stopped or replaced is not found: the caller refuses it.
    pub fn take_relayed(&self, request_id: &str) -> Result<Ticket, Error> {
        let (mut state, now) = self.state();
        if !self.vault_unlocked() {
            return Err(vault_locked());
        }
        let entry = state.by_request.get(request_id).ok_or_else(not_found)?;
        if !entry.ticket.request.relayed {
            return Err(Error::new(Code::FailedPrecondition, "operation is not a relayed request"));
        }
        let Some(outcome) = entry.ticket.outcome() else {
            return Err(Error::new(Code::FailedPrecondition, "relayed request is not resolved yet"));
        };
        let late = outcome == Outcome::Answered && overdue(&entry.ticket.request, now);
        let taken = state.forget(request_id).ok_or_else(not_found)?;
        if late {
            return Err(expired());
        }
        Ok(taken.ticket)
    }
}

fn check_limits(state: &State, spec: &Spec) -> Result<(), Error> {
    let waiting = || state.pending();
    let refused = |message: &'static str| Err(Error::new(Code::FailedPrecondition, message));
    if waiting().count() >= MAX_PENDING_PER_HOST {
        return refused("interaction pending request limit reached for the host");
    }
    let (limit, message) = if spec.relayed {
        (MAX_PENDING_RELAYED_PER_SESSION, "session has too many pending interaction requests")
    } else {
        (MAX_PENDING_NATIVE_PER_SESSION, "session already has a pending native interaction request")
    };
    let of_session =
        waiting().filter(|e| e.ticket.request.relayed == spec.relayed && e.ticket.request.binding.session_id == spec.binding.session_id);
    if of_session.count() >= limit {
        return refused(message);
    }
    Ok(())
}

pub(crate) fn not_found() -> Error {
    Error::new(Code::InteractionNotFound, "interaction request not found")
}

pub(crate) fn vault_locked() -> Error {
    Error::new(Code::FailedPrecondition, "vault is locked")
}

pub(crate) fn expired() -> Error {
    Error::new(Code::DeadlineExceeded, "interaction request has expired")
}

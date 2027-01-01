//! The requests of one host incarnation: opening them, reading them, expiring them and handing a
//! vendor its answer. Every change happens under one lock; its events are sent under the same
//! lock once the change is whole, so they leave in the order the changes happened.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;

use crate::policy::TagPolicy;
use crate::state::{Entry, Now, Out, State};
use crate::types::{Kind, Outcome, Resolution, Spec, Ticket};
use crate::{
    spec, vendor_operation_key, MAX_PENDING_ACTIONS_PER_SESSION, MAX_PENDING_BYTES, MAX_PENDING_BYTES_PER_SESSION,
    MAX_PENDING_NATIVE_PER_SESSION, MAX_PENDING_PER_HOST, MAX_PENDING_RELAYED_PER_SESSION,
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
type Uptime = dyn Fn() -> Duration + Send + Sync;

/// The ports of an [`Owner`].
pub struct Config {
    pub clock: Arc<dyn Clock>,
    /// The time since boot, suspended time included ([`crate::since_boot`]). A deadline passes
    /// when either clock says so.
    pub uptime: Box<Uptime>,
    pub ids: Arc<dyn IdGenerator>,
    /// The host incarnation, as the event topic stamps it.
    pub incarnation: String,
    pub tags: Option<Arc<dyn TagPolicy>>,
    /// Whether the vault is unlocked now. While it is not, nothing can be allowed.
    pub vault_unlocked: Box<Unlocked>,
    /// Called under the owner's lock, after the change it tells of: it may only publish, and
    /// must not call the owner back.
    pub events: Box<Sink>,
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

    /// Runs one change under the lock and then sends what it queued.
    pub(crate) fn change<R>(&self, change: impl FnOnce(&mut State, Now) -> R) -> R {
        self.change_then(change, |result| result)
    }

    /// [`Owner::change`], and `then` with the lock still held, after the events went out.
    fn change_then<R, T>(&self, change: impl FnOnce(&mut State, Now) -> R, then: impl FnOnce(R) -> T) -> T {
        let mut state = self.state();
        let now = Now { wall: self.config.clock.now(), uptime: (self.config.uptime)() };
        state.prune(now);
        let result = change(&mut state, now);
        // One at a time: what a failing sink did not get goes out with the next call.
        while let Some(out) = state.outbox.pop_front() {
            (self.config.events)(match &out {
                Out::Requested(ticket) => Event::Requested(ticket),
                Out::Resolved(request_id, outcome) => Event::Resolved(Resolved { request_id, outcome: *outcome }),
            });
        }
        then(result)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn vault_unlocked(&self) -> bool {
        (self.config.vault_unlocked)()
    }

    /// Opens the request of `spec.operation_id`, or reads it back. The flag says whether this call
    /// opened it: only that caller delivers the answer. A ticket may come back already ended.
    ///
    /// An operation id bound to other content is refused. For a vendor's request the old one dies
    /// with it: the vendor no longer means what the card shows, so its answer may not be used.
    /// So it does when the new content is itself refused.
    pub fn ensure(&self, spec: Spec) -> Result<(Ticket, bool), Error> {
        if let Err(err) = spec::validate(&spec, self.config.tags.as_deref()) {
            // Only a request that names its own operation can replace what holds it.
            let b = &spec.binding;
            let own = vendor_operation_key(&b.session_id, &b.turn_id, &b.vendor_request_id).is_ok_and(|key| key == spec.operation_id);
            if spec.relayed && own {
                self.change(|state, now| replace(state, now, &spec));
            }
            return Err(err);
        }
        self.change(|state, now| self.open(state, now, spec))
    }

    fn open(&self, state: &mut State, now: Now, spec: Spec) -> Result<(Ticket, bool), Error> {
        if let Some(id) = state.by_operation.get(&spec.operation_id).cloned() {
            if let Some(entry) = state.by_request.get(&id) {
                if !entry.ticket.request.same_request(&spec) {
                    replace(state, now, &spec);
                    return Err(Error::new(Code::AlreadyExists, "operation ID is already bound to a different request"));
                }
                state.expire(&id, now);
                if let Some(entry) = state.by_request.get(&id) {
                    return Ok((entry.ticket.clone().without_secrets(), false));
                }
            }
        }
        let binding = &spec.binding;
        if state.cancelled_turns.iter().any(|(session, turn)| *session == binding.session_id && *turn == binding.turn_id) {
            let mut ticket = self.ticket(spec, now.wall)?;
            let mut resolution = Resolution::new(Outcome::Cancelled, now.wall);
            resolution.turn_cancelled = true;
            ticket.resolution = Some(resolution);
            return Ok((ticket, true));
        }
        // Overdue ones end first, so that what waits stays bounded with or without the timer.
        state.expire_overdue(now);
        let bytes = spec.bytes();
        check_limits(state, &spec, bytes)?;
        let grant = (!spec.relayed).then(|| self.grant_key(&spec.binding)).flatten();
        let deadline = spec.expires_at.map(|at| now.uptime + at.duration_since(now.wall).unwrap_or_default());
        let ticket = self.ticket(spec, now.wall)?;
        let id = ticket.request_id.clone();
        let mut entry = Entry { ticket, grant, deadline, bytes, ended: None };
        let immediate = if state.draining {
            Some(Outcome::Cancelled)
        } else if !self.vault_unlocked() {
            Some(Outcome::Unavailable)
        } else if entry.overdue(now) {
            Some(Outcome::Expired)
        } else {
            let offered = entry.ticket.request.offers.contains(&Outcome::AllowedSession);
            entry.grant.as_ref().filter(|key| offered && state.grants.contains(key)).map(|_| Outcome::AllowedSession)
        };
        if let Some(outcome) = immediate {
            let mut resolution = Resolution::new(outcome, now.wall);
            if outcome == Outcome::AllowedSession {
                resolution.receipt_id = self.new_id()?;
            }
            entry.end(resolution, now.uptime);
            state.outbox.push_back(Out::Resolved(id.clone(), outcome));
        } else {
            state.outbox.push_back(Out::Requested(Box::new(entry.ticket.clone())));
        }
        let ticket = entry.ticket.clone();
        state.by_operation.insert(ticket.request.operation_id.clone(), id.clone());
        state.by_request.insert(id, entry);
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
        self.change(|state, now| {
            state.expire(request_id, now);
            Some(state.by_request.get(request_id)?.ticket.clone().without_secrets())
        })
    }

    /// The requests that wait for an answer, oldest first. Reading resolves nothing.
    pub fn pending(&self) -> Vec<Ticket> {
        let mut pending: Vec<Ticket> =
            self.change(|state, now| state.pending().filter(|entry| !entry.overdue(now)).map(|entry| entry.ticket.clone()).collect());
        pending.sort_by(|a, b| (a.created_at, &a.request_id).cmp(&(b.created_at, &b.request_id)));
        pending
    }

    /// What waits, in no order, and `read` of what the event sink made of it, of one moment: the
    /// lock is held over both, and every change so far was told before `read` runs, the end of a
    /// request past its deadline too. `read` must not call the owner.
    pub fn pending_with<T>(&self, read: impl FnOnce() -> T) -> (Vec<Ticket>, T) {
        self.change_then(
            |state, now| {
                state.expire_overdue(now);
                state.pending().map(|entry| entry.ticket.clone()).collect::<Vec<_>>()
            },
            |pending| (pending, read()),
        )
    }

    /// How long until the nearest deadline of a waiting request or an unclaimed receipt, for the
    /// one timer that expires them.
    pub fn next_expiry(&self) -> Option<Duration> {
        self.change(|state, now| state.by_request.values().filter(|e| e.usable()).filter_map(|e| e.remaining(now)).min())
    }

    /// Ends the requests and receipts past their deadline.
    pub fn expire_due(&self) {
        self.change(State::expire_overdue);
    }

    /// Hands out how a vendor's request ended, once, and drops its content. It takes the request
    /// id that [`Owner::ensure`] gave, so the answer of another request can never be taken for it.
    /// Fails while the vault is locked, while the request still waits, and after its deadline.
    /// A request that was withdrawn, stopped or replaced is not found: the caller refuses it.
    pub fn take_relayed(&self, request_id: &str) -> Result<Ticket, Error> {
        self.change(|state, now| {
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
            let late = outcome == Outcome::Answered && entry.overdue(now);
            let taken = state.forget(request_id).ok_or_else(not_found)?;
            if late {
                state.outbox.push_back(Out::Resolved(request_id.to_string(), Outcome::Expired));
                return Err(expired());
            }
            Ok(taken.ticket)
        })
    }
}

/// Ends the vendor request that holds the operation id of `spec`, when its content is another.
fn replace(state: &mut State, now: Now, spec: &Spec) {
    let Some(id) = state.by_operation.get(&spec.operation_id).cloned() else { return };
    let other = |entry: &Entry| entry.ticket.request.relayed && !entry.ticket.request.same_request(spec);
    if state.by_request.get(&id).is_some_and(other) {
        state.withdraw(&id, now, false);
        state.forget(&id);
    }
}

fn check_limits(state: &State, spec: &Spec, bytes: usize) -> Result<(), Error> {
    let refused = |message: &'static str| Err(Error::new(Code::FailedPrecondition, message));
    let full = state.pending().map(|entry| entry.bytes).sum::<usize>() + bytes > MAX_PENDING_BYTES;
    if full || state.pending().count() >= MAX_PENDING_PER_HOST {
        return refused("interaction pending request limit reached for the host");
    }
    let action = spec.kind == Kind::Action;
    let (limit, message) = if spec.relayed {
        (MAX_PENDING_RELAYED_PER_SESSION, "session has too many pending interaction requests")
    } else if action {
        (MAX_PENDING_ACTIONS_PER_SESSION, "session already has an action that waits for the user")
    } else {
        (MAX_PENDING_NATIVE_PER_SESSION, "session already has a pending native interaction request")
    };
    let own = |e: &&Entry| e.ticket.request.binding.session_id == spec.binding.session_id;
    if state.pending().filter(own).map(|e| e.bytes).sum::<usize>() + bytes > MAX_PENDING_BYTES_PER_SESSION {
        return refused("session has too many pending interaction requests");
    }
    let alike = |e: &&Entry| e.ticket.request.relayed == spec.relayed && (e.ticket.request.kind == Kind::Action) == action;
    let of_session = state.pending().filter(own).filter(alike);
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

//! What the owner keeps, and how a request leaves it. Events are queued here and sent once every
//! change of a call is made, so a sink that fails cannot leave a change half done.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::session::GrantKey;
use crate::types::{Kind, Outcome, Resolution, Ticket};
use crate::{MAX_KEPT_BYTES, MAX_RESOLVED, RESOLVED_RETENTION};

/// Both clocks, read once per call.
#[derive(Clone, Copy)]
pub(crate) struct Now {
    pub(crate) wall: SystemTime,
    /// Since boot, the time the machine was suspended included. It never goes back.
    pub(crate) uptime: Duration,
}

pub(crate) struct Entry {
    pub(crate) ticket: Ticket,
    /// The grant an `allowed_session` answer to this request records, when it may record one.
    pub(crate) grant: Option<GrantKey>,
    /// The deadline on the clock that never goes back.
    pub(crate) deadline: Option<Duration>,
    /// The content of the request.
    pub(crate) bytes: usize,
    /// When it ended, on the clock that never goes back.
    pub(crate) ended: Option<Duration>,
}

impl Entry {
    /// Whether either clock says the deadline has passed, so that setting the wall clock back
    /// cannot lengthen it.
    pub(crate) fn overdue(&self, now: Now) -> bool {
        self.ticket.request.expires_at.is_some_and(|at| now.wall >= at) || self.deadline.is_some_and(|at| now.uptime >= at)
    }

    /// How long until it expires; `None` for a request without a deadline.
    pub(crate) fn remaining(&self, now: Now) -> Option<Duration> {
        let wall = self.ticket.request.expires_at?.duration_since(now.wall).unwrap_or_default();
        Some(self.deadline.map_or(wall, |at| wall.min(at.saturating_sub(now.uptime))))
    }

    /// An approval or an answer that nothing has used yet.
    pub(crate) fn undelivered(&self) -> bool {
        self.ticket.resolution.as_ref().is_some_and(|resolution| {
            !resolution.receipt_id.is_empty() || (self.ticket.request.relayed && resolution.outcome == Outcome::Answered)
        })
    }

    /// Still waits, or holds a receipt that can be claimed: something its deadline can end.
    pub(crate) fn usable(&self) -> bool {
        self.ticket.resolution.as_ref().is_none_or(|resolution| !resolution.receipt_id.is_empty())
    }

    /// Records how it ended. The body of an action says what would run: nothing reads it after.
    pub(crate) fn end(&mut self, resolution: Resolution, uptime: Duration) {
        self.ticket.resolution = Some(resolution);
        self.ended = Some(uptime);
        if self.ticket.request.kind == Kind::Action {
            let body = std::mem::take(&mut Arc::make_mut(&mut self.ticket.request).body);
            self.bytes -= body.len();
        }
    }

    /// Everything of this entry that holds content.
    fn held(&self) -> usize {
        self.bytes + self.ticket.resolution.as_ref().map_or(0, Resolution::bytes)
    }
}

/// An event that waits to be sent.
pub(crate) enum Out {
    Requested(Box<Ticket>),
    Resolved(String, Outcome),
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
    pub(crate) outbox: VecDeque<Out>,
}

impl State {
    pub(crate) fn pending(&self) -> impl Iterator<Item = &Entry> {
        self.by_request.values().filter(|entry| entry.ticket.resolution.is_none())
    }

    /// Ends a request that still waits. Does nothing to one that has ended.
    pub(crate) fn resolve(&mut self, request_id: &str, resolution: Resolution, now: Now) {
        let Some(entry) = self.by_request.get_mut(request_id) else { return };
        if entry.ticket.resolution.is_some() {
            return;
        }
        self.outbox.push_back(Out::Resolved(request_id.to_string(), resolution.outcome));
        entry.end(resolution, now.uptime);
    }

    pub(crate) fn expire(&mut self, request_id: &str, now: Now) {
        if self.by_request.get(request_id).is_some_and(|entry| entry.overdue(now)) {
            self.resolve(request_id, Resolution::new(Outcome::Expired, now.wall), now);
        }
    }

    /// A receipt past its deadline: the answers it carried are dropped with it, and that is said.
    pub(crate) fn lapse(&mut self, request_id: &str, now: Now) {
        let Some(entry) = self.by_request.get_mut(request_id) else { return };
        let receipt = entry.ticket.resolution.as_ref().is_some_and(|resolution| !resolution.receipt_id.is_empty());
        if !receipt || !entry.overdue(now) {
            return;
        }
        entry.ticket.resolution = Some(Resolution::new(Outcome::Expired, now.wall));
        entry.ended = Some(now.uptime);
        self.outbox.push_back(Out::Resolved(request_id.to_string(), Outcome::Expired));
    }

    /// Ends what is past its deadline: waiting requests and unclaimed receipts.
    pub(crate) fn expire_overdue(&mut self, now: Now) {
        let due = self.by_request.values().filter(|entry| entry.usable() && entry.overdue(now));
        let due: Vec<String> = due.map(|entry| entry.ticket.request_id.clone()).collect();
        for id in due {
            self.expire(&id, now);
            self.lapse(&id, now);
        }
    }

    /// Takes back what a request could still allow: a waiting one is cancelled, and so is one
    /// whose answer or receipt was not used, which is said, so that nobody keeps reading it as
    /// answered.
    pub(crate) fn withdraw(&mut self, request_id: &str, now: Now, turn_cancelled: bool) {
        let mut cancelled = Resolution::new(Outcome::Cancelled, now.wall);
        cancelled.turn_cancelled = turn_cancelled;
        let Some(entry) = self.by_request.get_mut(request_id) else { return };
        if entry.undelivered() {
            entry.ticket.resolution = Some(cancelled);
            entry.ended = Some(now.uptime);
            self.outbox.push_back(Out::Resolved(request_id.to_string(), Outcome::Cancelled));
        } else {
            self.resolve(request_id, cancelled, now);
        }
    }

    /// Drops a request and, when it is still the operation's newest, the operation.
    pub(crate) fn forget(&mut self, request_id: &str) -> Option<Entry> {
        let entry = self.by_request.remove(request_id)?;
        let operation = &entry.ticket.request.operation_id;
        if self.by_operation.get(operation).is_some_and(|newest| newest == request_id) {
            self.by_operation.remove(operation);
        }
        Some(entry)
    }

    /// Forgets old results, then more while too many or too much is kept: what nothing can use
    /// first, an answer or receipt not yet fetched last, the oldest first within each.
    pub(crate) fn prune(&mut self, now: Now) {
        let mut resolved: Vec<(bool, SystemTime, String, usize)> = self
            .by_request
            .iter()
            .filter_map(|(id, entry)| entry.ticket.resolution.as_ref().map(|r| (entry.undelivered(), r.at, id.clone(), entry.held())))
            .collect();
        resolved.sort_unstable();
        let mut bytes: usize = self.by_request.values().map(Entry::held).sum();
        let mut left = resolved.len();
        for (undelivered, at, id, held) in resolved {
            // Either clock: a wall clock set back keeps nothing longer.
            let old = now.wall.duration_since(at).is_ok_and(|age| age >= RESOLVED_RETENTION)
                || self
                    .by_request
                    .get(&id)
                    .and_then(|entry| entry.ended)
                    .is_some_and(|ended| now.uptime.saturating_sub(ended) >= RESOLVED_RETENTION);
            if !old && left <= MAX_RESOLVED && bytes <= MAX_KEPT_BYTES {
                continue;
            }
            left -= 1;
            bytes -= held;
            if undelivered {
                self.outbox.push_back(Out::Resolved(id.clone(), Outcome::Cancelled));
            }
            self.forget(&id);
        }
    }
}

//! What ends requests and grants: the end of a session, a stopped turn, a withdrawn or
//! invalidated request, a workspace configuration change, a vault lock and the host stopping.

use std::time::SystemTime;

use crate::owner::{Entry, Owner, State};
use crate::types::{Binding, Outcome, Resolution, Ticket};
use crate::{MAX_CANCELLED_TURNS, MAX_GRANTS};

/// The exact scope of a session grant. A change of any part asks again.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct GrantKey {
    session_id: String,
    workspace_id: String,
    scope_key: String,
    target_revision: String,
    env_revision: u64,
    env_tag: String,
}

impl State {
    pub(crate) fn grant(&mut self, key: GrantKey) {
        if self.grants.len() < MAX_GRANTS {
            self.grants.insert(key);
        }
    }

    /// The ids of the requests `matching` picks.
    fn ids(&self, matching: impl Fn(&Ticket) -> bool) -> Vec<String> {
        self.by_request.values().filter(|entry| matching(&entry.ticket)).map(|entry| entry.ticket.request_id.clone()).collect()
    }
}

impl Owner {
    /// The grant a check of one of Fugue's tools may record or use, when it may at all: never
    /// for a target whose tag asks every time.
    pub(crate) fn grant_key(&self, b: &Binding) -> Option<GrantKey> {
        if !b.vendor_request_id.is_empty() || b.grant_scope_key.is_empty() {
            return None;
        }
        let env_revision = if b.has_target {
            let tags = self.config.tags.as_ref()?;
            if tags.requires_confirmation(&b.env_tag) {
                return None;
            }
            tags.policy_revision(&b.env_tag)
        } else {
            0
        };
        Some(GrantKey {
            session_id: b.session_id.clone(),
            workspace_id: b.workspace_id.clone(),
            scope_key: b.grant_scope_key.clone(),
            target_revision: b.target_revision.clone(),
            env_revision,
            env_tag: b.env_tag.clone(),
        })
    }

    /// Whether a session grant covers `binding` now.
    pub fn has_grant(&self, binding: &Binding) -> bool {
        let Some(key) = self.grant_key(binding) else { return false };
        self.state().0.grants.contains(&key)
    }

    /// Ends one request for good. A pending one is cancelled. A vendor's is dropped, so that no
    /// answer of it can be delivered; a receipt is dropped, so that nothing can run on it.
    fn revoke(&self, state: &mut State, request_id: &str, now: SystemTime, turn_cancelled: bool) {
        let Some(entry) = state.by_request.get_mut(request_id) else { return };
        let mut cancelled = Resolution::new(Outcome::Cancelled, now);
        cancelled.turn_cancelled = turn_cancelled;
        self.resolve(entry, cancelled);
        if entry.ticket.request.relayed {
            state.forget(request_id);
            return;
        }
        strip(entry);
        let operation = &entry.ticket.request.operation_id;
        if state.by_operation.get(operation).is_some_and(|newest| newest == request_id) {
            state.by_operation.remove(operation);
        }
    }

    fn revoke_matching(&self, state: &mut State, now: SystemTime, turn_cancelled: bool, matching: impl Fn(&Ticket) -> bool) {
        for id in state.ids(matching) {
            self.revoke(state, &id, now, turn_cancelled);
        }
    }

    /// The session ended, or was purged: nothing it asked or was granted remains.
    pub fn reset_session(&self, session_id: &str) {
        let (mut state, now) = self.state();
        state.cancelled_turns.retain(|(session, _)| session != session_id);
        state.grants.retain(|key| key.session_id != session_id);
        self.revoke_matching(&mut state, now, false, |ticket| ticket.request.binding.session_id == session_id);
    }

    /// The user stopped a turn. What it asked is cancelled, an answer it has not yet received is
    /// dropped, and a late request of it is answered as cancelled.
    pub fn cancel_turn(&self, session_id: &str, turn_id: &str) {
        if session_id.is_empty() || turn_id.is_empty() {
            return;
        }
        let (mut state, now) = self.state();
        let turn = (session_id.to_string(), turn_id.to_string());
        if !state.cancelled_turns.contains(&turn) {
            if state.cancelled_turns.len() >= MAX_CANCELLED_TURNS {
                state.cancelled_turns.pop_front();
            }
            state.cancelled_turns.push_back(turn);
        }
        self.revoke_matching(&mut state, now, true, |ticket| {
            let b = &ticket.request.binding;
            b.session_id == session_id && b.turn_id == turn_id
        });
    }

    /// The vendor withdrew one of its requests.
    pub fn cancel_vendor_request(&self, session_id: &str, vendor_request_id: &str) {
        if vendor_request_id.is_empty() {
            return;
        }
        let (mut state, now) = self.state();
        self.revoke_matching(&mut state, now, false, |ticket| {
            let request = &ticket.request;
            request.relayed && request.binding.session_id == session_id && request.binding.vendor_request_id == vendor_request_id
        });
    }

    /// The check of one of Fugue's tools was reset: its request and receipt are void.
    pub fn invalidate_operation(&self, operation_id: &str) {
        let (mut state, now) = self.state();
        if let Some(id) = state.by_operation.get(operation_id).cloned() {
            self.revoke(&mut state, &id, now, false);
        }
    }

    /// A workspace's configuration changed: its grants end, and a request still waiting records
    /// none when it is answered.
    pub fn invalidate_workspace_grants(&self, workspace_id: &str) {
        let (mut state, _) = self.state();
        state.grants.retain(|key| key.workspace_id != workspace_id);
        for entry in state.by_request.values_mut() {
            if entry.ticket.request.binding.workspace_id == workspace_id {
                entry.grant = None;
            }
        }
    }

    /// The vault locked: every grant and receipt ends, every waiting request is cancelled and no
    /// answer taken before the lock is delivered.
    pub fn on_vault_locked(&self) {
        let (mut state, now) = self.state();
        state.grants.clear();
        self.revoke_matching(&mut state, now, false, |_| true);
    }

    /// The host is stopping: like [`Owner::on_vault_locked`], and nothing new is asked.
    pub fn shutdown(&self) {
        let (mut state, now) = self.state();
        state.draining = true;
        state.grants.clear();
        self.revoke_matching(&mut state, now, false, |_| true);
    }
}

/// Removes what a resolved request of Fugue's tools could still be used for.
fn strip(entry: &mut Entry) {
    entry.grant = None;
    if let Some(resolution) = &mut entry.ticket.resolution {
        resolution.receipt_id.clear();
        resolution.answers.clear();
    }
}

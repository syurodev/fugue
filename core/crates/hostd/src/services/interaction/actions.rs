//! The entries of what the user is asked to do: opened and claimed for the screen requests, which
//! hear how each one ended.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use fugue_interaction::{native_operation_key, Binding, Kind, Outcome, Spec};
use fugue_platform::errcode::Error;

use super::Approvals;

/// What is told how an entry ended. It runs under the owner's lock: it may not call the owner.
pub(crate) type Ended = Box<dyn Fn(&str, Outcome) + Send + Sync>;

/// Set once, by whoever keeps the records, after the owner exists.
pub(super) type Listener = Arc<OnceLock<Ended>>;

/// The user's stops of each session. Apart from the owner: it is read under the lock of the
/// screen requests, which is taken after the owner's.
#[derive(Default)]
pub(super) struct Stops(Mutex<HashMap<String, u64>>);

impl Stops {
    fn counts(&self) -> MutexGuard<'_, HashMap<String, u64>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One entry to open.
pub(crate) struct Action<'a> {
    pub(crate) session_id: &'a str,
    pub(crate) workspace_id: &'a str,
    pub(crate) label: &'a str,
    pub(crate) body: String,
    pub(crate) changes: bool,
    pub(crate) lifetime: Duration,
}

impl Approvals {
    pub(crate) fn listen(&self, listener: Ended) {
        // A host has one: a second is not taken.
        let _ = self.listener.set(listener);
    }

    /// Shows the entry in the chat and the Inbox and answers its id. `id` names its operation.
    pub(crate) fn ask_action(&self, id: String, action: Action<'_>) -> Result<String, Error> {
        let Action { session_id, workspace_id, label, body, changes, lifetime } = action;
        let binding = Binding {
            session_id: session_id.to_owned(),
            workspace_id: workspace_id.to_owned(),
            invocation_id: id.clone(),
            attempt_id: id.clone(),
            check_generation: 1,
            tool_name: "fugue_ui_request".to_owned(),
            ..Binding::default()
        };
        let spec = Spec {
            operation_id: native_operation_key(&id, &id, 1)?,
            kind: Kind::Action,
            summary: label.to_owned(),
            body,
            risk: if changes { "write" } else { "read" }.to_owned(),
            expires_at: Some(self.clock.now() + lifetime),
            binding,
            ..Spec::default()
        };
        Ok(self.owner.ensure(spec)?.0.request_id)
    }

    /// The user stopped the session. Counted first: an ask of before then sees the stop, or its
    /// entry is there to be taken back.
    pub(crate) fn stop_actions(&self, session_id: &str) {
        *self.stops.counts().entry(session_id.to_owned()).or_default() += 1;
        self.retract_action(session_id);
    }

    pub(crate) fn stops(&self, session_id: &str) -> u64 {
        self.stops.counts().get(session_id).copied().unwrap_or_default()
    }

    /// Takes back the action of the session that waits.
    pub(crate) fn retract_action(&self, session_id: &str) {
        self.owner.withdraw_actions(session_id);
    }

    /// See [`fugue_interaction::Owner::start`].
    pub(crate) fn claim_action(&self, request_id: &str) -> Result<(), Error> {
        self.owner.start(request_id)
    }

    /// How the entry ended; `None` while it waits, and for one the owner no longer has.
    pub(crate) fn action_outcome(&self, request_id: &str) -> Option<Outcome> {
        self.owner.lookup(request_id).and_then(|ticket| ticket.outcome())
    }
}

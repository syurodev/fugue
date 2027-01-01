//! The seams of the session runtime: the turn snapshots (`services::snapshots`) and the way a
//! vendor's permission requests and questions reach the user (`services/interaction`).

use std::path::Path;
use std::sync::Arc;

use fugue_platform::redact::Secret;
use fugue_snapshot::TurnEnd;
#[cfg(test)]
use fugue_transcript::{TurnDiffMetadata, TURN_DIFF_UNAVAILABLE};
use fugue_vendor_contract::{ServerRequest, Session};
use futures::future::BoxFuture;
#[cfg(test)]
use futures::FutureExt;
use tokio::sync::OwnedMutexGuard;

/// The difference a turn made in its working directory, and the baseline it is taken against.
pub(crate) trait TurnSnapshots: Send + Sync {
    /// A session runs in `cwd` from now: what can be prepared for its turns is.
    fn attach(&self, _session: &str, _cwd: &Path) {}
    /// The baseline of a turn that is about to start; `None` when none could be taken. The turn
    /// never fails for it.
    fn begin<'a>(&'a self, session: &'a str, cwd: &'a Path) -> BoxFuture<'a, Option<String>>;
    /// Releases the baseline of a turn that never started.
    fn discard<'a>(&'a self, session: &'a str, baseline: Option<String>) -> BoxFuture<'a, ()>;
    /// The turn that `begin` preceded exists now, for the overlap of sessions.
    fn track(&self, _session: &str, _turn: &str, _cwd: &Path) {}
    /// What to record of a turn that ends, from the baseline `begin` gave; it releases it.
    fn end<'a>(&'a self, session: &'a str, turn: &'a str, baseline: Option<String>) -> BoxFuture<'a, TurnEnd>;
    /// The session ended: nothing of it is held any more.
    fn release(&self, _session: &str) {}
}

/// For the tests of the runtime itself: every turn records that its changes could not be read.
#[cfg(test)]
pub(crate) struct NoSnapshots;

#[cfg(test)]
impl TurnSnapshots for NoSnapshots {
    fn begin<'a>(&'a self, _session: &'a str, _cwd: &'a Path) -> BoxFuture<'a, Option<String>> {
        async { None }.boxed()
    }

    fn discard<'a>(&'a self, _session: &'a str, _baseline: Option<String>) -> BoxFuture<'a, ()> {
        async {}.boxed()
    }

    fn end<'a>(&'a self, _session: &'a str, _turn: &'a str, _baseline: Option<String>) -> BoxFuture<'a, TurnEnd> {
        async {
            let metadata = TurnDiffMetadata {
                status: TURN_DIFF_UNAVAILABLE.to_owned(),
                files_added: 0,
                files_modified: 0,
                files_deleted: 0,
                files_renamed: 0,
                lines_added: 0,
                lines_removed: 0,
                overlapped: false,
            };
            TurnEnd { metadata, content: None, notice: None, scan_incomplete: false, left: Default::default() }
        }
        .boxed()
    }
}

/// A vendor's permission request or question, with what its session says about the answer.
pub(crate) struct Asking {
    pub(crate) session_id: String,
    pub(crate) workspace_id: String,
    /// The turn that runs; empty when no one turn can be named.
    pub(crate) turn_id: String,
    pub(crate) request: ServerRequest,
    pub(crate) session: Arc<dyn Session>,
    pub(crate) gate: Arc<dyn AnswerGate>,
}

/// The session's say over an answer.
pub(crate) trait AnswerGate: Send + Sync {
    /// Whether an answer may still reach the vendor: the session is not closing and the user has
    /// not stopped the turn or cancelled its queued messages. Asked again right before the answer
    /// is written.
    fn open(&self, turn_id: &str) -> bool;
    /// Writes the user's decision to the session's journal; false when it was not written.
    fn record(&self, turn_id: String, decided: Decided) -> BoxFuture<'_, bool>;
    /// Holds the session's line of permission mode changes. An answer that may change the mode is
    /// written and recorded while it is held, so no other change comes between.
    fn mode_line(&self) -> BoxFuture<'_, OwnedMutexGuard<()>>;
    /// Records the mode the vendor has now.
    fn record_mode(&self) -> BoxFuture<'_, ()>;
    /// The user's decision could not reach a session that runs: the vendor would wait for ever,
    /// so the session is closed.
    fn undelivered(&self);
}

/// The journal's record of one decision. `payload` is content: the store seals it.
pub(crate) struct Decided {
    /// The vendor's name of what it asked.
    pub(crate) method: String,
    pub(crate) decision: String,
    pub(crate) payload: Secret<Vec<u8>>,
}

/// Where a vendor's permission request or question goes to be answered. An implementation answers
/// only through [`Session::resolve`], and never allows anything by itself.
pub(crate) trait RequestRelay: Send + Sync {
    /// Takes one request to the user. It must not block: the session goes on reading.
    fn relay(&self, asking: Asking);
    /// The vendor withdrew a request.
    fn cancel_request(&self, session_id: &str, request_id: &str);
    /// A turn ended or is being stopped: what it asked no longer waits.
    fn cancel_turn(&self, session_id: &str, turn_id: &str);
    /// What waits of a turn is taken back; the turn may yet go on and ask again.
    fn withdraw_turn(&self, session_id: &str, turn_id: &str);
    /// The user stopped what the session was doing: what it asks of the user outside a turn is
    /// taken back.
    fn user_stopped(&self, _session_id: &str) {}
    /// The session ended: nothing it asked waits any more.
    fn end_session(&self, session_id: &str);
    /// The host stops: every request ends and nothing new is asked.
    fn shutdown(&self);
}

/// For the tests of the runtime itself: every request is refused and the session goes on.
#[cfg(test)]
pub(crate) struct RefuseAll;

#[cfg(test)]
impl RequestRelay for RefuseAll {
    fn relay(&self, asking: Asking) {
        tokio::spawn(async move {
            let refusal = fugue_vendor_contract::Decision { failed: true, ..Default::default() };
            let _ = asking.session.resolve(&asking.request.request_id, refusal, Box::new(|| true)).await;
        });
    }

    fn cancel_request(&self, _session_id: &str, _request_id: &str) {}

    fn cancel_turn(&self, _session_id: &str, _turn_id: &str) {}
    fn withdraw_turn(&self, _session_id: &str, _turn_id: &str) {}

    fn end_session(&self, _session_id: &str) {}

    fn shutdown(&self) {}
}

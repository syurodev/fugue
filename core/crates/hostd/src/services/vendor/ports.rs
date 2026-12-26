//! The seams of the session runtime: the turn snapshots (`services::snapshots`) and the way a
//! vendor's permission requests and questions reach the user (FUG-623).

use std::path::Path;
use std::sync::Arc;

use fugue_snapshot::TurnEnd;
#[cfg(test)]
use fugue_transcript::{TurnDiffMetadata, TURN_DIFF_UNAVAILABLE};
use fugue_vendor_contract::{Decision, ServerRequest, Session};
use futures::future::BoxFuture;
#[cfg(test)]
use futures::FutureExt;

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
            TurnEnd { metadata, content: None, notice: None, scan_incomplete: false }
        }
        .boxed()
    }
}

/// Where a vendor's permission request or question goes to be answered. An implementation answers
/// only through [`Session::resolve`], and never allows anything by itself.
pub(crate) trait RequestRelay: Send + Sync {
    /// Takes one request to the user. It must not block: the session goes on reading.
    fn relay(&self, session_id: &str, request: ServerRequest, session: Arc<dyn Session>);
    /// The vendor withdrew a request.
    fn cancel_request(&self, session_id: &str, request_id: &str);
    /// A turn ended or is being stopped: what it asked no longer waits.
    fn cancel_turn(&self, session_id: &str, turn_id: &str);
}

/// Until approvals are served, every request is refused and the session goes on. The vendor is
/// told that no decision was obtained.
pub(crate) struct RefuseAll;

impl RequestRelay for RefuseAll {
    fn relay(&self, _session_id: &str, request: ServerRequest, session: Arc<dyn Session>) {
        tokio::spawn(async move {
            // A request the vendor withdrew meanwhile needs no answer; nothing else can fail
            // that this host could repair.
            let refusal = Decision { failed: true, ..Decision::default() };
            let _ = session.resolve(&request.request_id, refusal).await;
        });
    }

    fn cancel_request(&self, _session_id: &str, _request_id: &str) {}

    fn cancel_turn(&self, _session_id: &str, _turn_id: &str) {}
}

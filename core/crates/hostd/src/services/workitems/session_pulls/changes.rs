//! A read asked for because a session did something that may have moved its requests (FUG-717): it merged, closed,
//! reopened or readied one, or its vendor said that its code change moved. One read, as after a request is created:
//! in line once, nothing while the vault is locked, a request that failed lately waits, and nothing polls.

use fugue_vault::State;
use fugue_vendorstore::SessionPull;

use super::Shared;

impl Shared {
    pub(super) fn changed(&self, session: &str) {
        let under = self.vault.snapshot();
        if under.state != State::Unlocked || !self.gh.found() {
            return;
        }
        self.line_up(session, |asked| asked.changed = true);
        // A lock between the look at the vault and the push emptied the queue before it.
        if !self.open(&under) {
            self.waiting.wipe();
        }
    }

    /// Whether such a read has nothing to ask about: no request that can still move and none still to be decided.
    pub(super) async fn settled(&self, session: &str) -> bool {
        let pulls = self.records().session_pulls(session).await;
        let noted = self.records().candidates(session).await;
        matches!((pulls, noted), (Ok(pulls), Ok(noted)) if noted.is_empty() && pulls.iter().all(|pull| pull.state == "merged"))
    }

    /// Whether a change may have moved this one, however lately it was read. A merged one stays merged.
    pub(super) fn may_have_moved(&self, pull: &SessionPull) -> bool {
        pull.state != "merged" && !self.failed_lately(&pull.repo, pull.number)
    }
}

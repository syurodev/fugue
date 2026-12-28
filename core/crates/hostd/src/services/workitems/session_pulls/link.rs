//! Which requests a session created: from each call as it is committed, and once from the calls
//! stored before. The rules are in `created`.

use fugue_vault::State;

use super::super::created::{created, TOOLS};
use super::{Call, Shared};

/// The sessions of one page of the pass.
const SESSIONS: usize = 50;
/// The calls of one page, and the most of one session that the pass reads, the newest first.
const PAGE: usize = 100;
const MAX_CALLS: usize = 2000;

impl Shared {
    pub(super) async fn call(&self, call: Call) {
        let found = created(&call.tool, &call.input, &call.output);
        self.link(&call.session, found).await;
    }

    /// Records that `session` created `found`; a new one is read and told of. False when the
    /// store did not take them.
    async fn link(&self, session: &str, mut found: Vec<(String, i64)>) -> bool {
        if found.is_empty() {
            return true;
        }
        let mask = self.transcripts.mask();
        if mask.ready().await.is_err() {
            return false;
        }
        // A name the masker would change holds a protected value, and is not written.
        found.retain(|(repo, _)| mask.redact(repo) == repo.as_str());
        match self.records().link_pulls(session, found).await {
            Ok(0) => true,
            Ok(_) => {
                self.vendors.pulls_changed(session);
                self.schedule(session);
                true
            }
            Err(err) => {
                self.warn("link", err.code());
                false
            }
        }
    }

    /// Looks through the sessions stored before, each once, whenever the vault is unlocked.
    pub(super) async fn pass(&self) {
        let mut changes = self.vault.observe();
        loop {
            if self.vault.snapshot().state == State::Unlocked {
                self.look_through().await;
            }
            if !changes.changed().await {
                return;
            }
        }
    }

    /// Stops at the first failure: the sessions not marked are taken up at the next unlock.
    async fn look_through(&self) {
        loop {
            let sessions = match self.records().unscanned_sessions(SESSIONS).await {
                Ok(sessions) => sessions,
                Err(err) => return self.warn("list the sessions", err.code()),
            };
            if sessions.is_empty() {
                return;
            }
            for session in sessions {
                if !self.look(&session).await {
                    return;
                }
                if let Err(err) = self.records().mark_scanned(&session).await {
                    return self.warn("mark a session", err.code());
                }
            }
        }
    }

    /// False when the session could not be read to its end.
    async fn look(&self, session: &str) -> bool {
        let (mut before, mut read) = (i64::MAX, 0);
        let mut found = Vec::new();
        while read < MAX_CALLS {
            let calls = match self.records().succeeded_calls(session, TOOLS, before, PAGE).await {
                Ok(calls) => calls,
                Err(err) => {
                    self.warn("list the calls", err.code());
                    return false;
                }
            };
            let Some(&(_, last)) = calls.last() else { break };
            (before, read) = (last, read + calls.len());
            for (item, _) in calls {
                match self.transcripts.shell_call(session, &item).await {
                    Ok(Some(call)) => found.push(created(&call.tool, &call.input, &call.output)),
                    // Locked meanwhile.
                    Ok(None) => return false,
                    // One broken item does not hold the others back.
                    Err(err) => self.warn("read a call", err.code()),
                }
            }
        }
        // In the order they were made, so that the newest is linked last.
        self.link(session, found.into_iter().rev().flatten().collect()).await
    }
}

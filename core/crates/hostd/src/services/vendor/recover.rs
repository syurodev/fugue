//! What is in doubt about a stopped session's old process tree: found at the start of the host,
//! or when a stop could not be proved. Only a confirmed tree is a proof; a confirmed leader lets
//! the user, and nobody else, resume with a warning.

use fugue_platform::errcode::Error;
use fugue_process::{reap, Identity, ReapOptions};
use fugue_vendorstore::Session as Record;

use super::VendorSessions;
use crate::config::LogLevel;

/// Why the old tree of a session is not known to be gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Doubt {
    /// The leader is confirmed gone; something it started may still run.
    LeaderGone,
    Unconfirmed,
}

/// What a resume may do about the old tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StopState {
    Clear,
    /// Only a user's resume, with a warning.
    Leftover,
    Unproved,
}

/// A recorded process of a session.
pub(super) struct Recorded<'a> {
    pub(super) session_id: &'a str,
    pub(super) pid: i64,
    pub(super) start_token: &'a str,
    pub(super) scope_unit: &'a str,
}

impl VendorSessions {
    /// Ends what the recorded process left behind and says what is still in doubt about it.
    pub(super) async fn reap_recorded(&self, recorded: Recorded<'_>) -> Option<Doubt> {
        if recorded.pid <= 0 {
            return None;
        }
        let Ok(pid) = i32::try_from(recorded.pid) else { return Some(Doubt::Unconfirmed) };
        let identity = Identity { pid, start_token: recorded.start_token.to_owned(), scope_unit: recorded.scope_unit.to_owned() };
        let outcome = reap(&identity, &ReapOptions::default()).await;
        if !outcome.tree_confirmed_gone() && !outcome.leader_confirmed_gone {
            self.owners.orphaned(identity);
        }
        if outcome.tree_confirmed_gone() {
            return None;
        }
        let code = outcome.error.as_ref().map(|err| err.code().as_str()).unwrap_or_default();
        self.log(
            LogLevel::Warn,
            &format!(
                "reaping a leftover vendor process failed session_id={} proof_reason={} error_code={code}",
                recorded.session_id,
                outcome.proof.reason.as_str()
            ),
        );
        Some(if outcome.leader_confirmed_gone { Doubt::LeaderGone } else { Doubt::Unconfirmed })
    }

    /// The start of the host: the previous one's unfinished sessions become detached and their
    /// processes are ended. A tree that cannot be confirmed gone holds its session back; of the
    /// others, what was still running is marked unknown.
    pub(super) async fn recover(&self) -> Result<(), Error> {
        let records = self.transcripts.records();
        for identity in records.recover().await? {
            let recorded = Recorded {
                session_id: &identity.session_id,
                pid: identity.pid,
                start_token: &identity.start_token,
                scope_unit: &identity.scope_unit,
            };
            if let Some(doubt) = self.reap_recorded(recorded).await {
                self.hold(&identity.session_id, doubt);
                continue;
            }
            // A closed row takes no further write: what ran was settled as it was closed.
            if identity.closed_unproved {
                if let Err(err) = records.prove_closed_stop(&identity.session_id).await {
                    let line = format!("reconciling closed unproved vendor session failed session_id={}", identity.session_id);
                    self.log(LogLevel::Warn, &format!("{line} error_code={}", err.code()));
                }
            } else if let Err(failed) = self.settle_recovered(&identity.session_id).await {
                let line = format!("settling a recovered vendor session failed session_id={}", identity.session_id);
                self.log(LogLevel::Warn, &format!("{line} error_code={}", failed.code));
            }
        }
        Ok(())
    }

    pub(super) fn hold(&self, session: &str, doubt: Doubt) {
        self.doubts().insert(session.to_owned(), doubt);
    }

    pub(super) fn forget_doubt(&self, session: &str) {
        self.doubts().remove(session);
    }

    pub(super) fn stop_state(&self, info: &Record) -> StopState {
        let unproved = info.stop_proof == "unknown";
        if !unproved && info.state != "detached" {
            return StopState::Clear;
        }
        match self.doubts().get(&info.id) {
            Some(Doubt::LeaderGone) => StopState::Leftover,
            Some(Doubt::Unconfirmed) => StopState::Unproved,
            None if unproved => StopState::Unproved,
            None => StopState::Clear,
        }
    }
}

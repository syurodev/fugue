//! What is in doubt about a stopped session's old process tree: found at the start of the host,
//! or when a stop could not be proved. Only a confirmed tree is a proof; a confirmed leader lets
//! the user, and nobody else, resume with a warning.

use fugue_platform::errcode::{Code, Error};
use fugue_process::{reap, Identity, ReapOptions};
use fugue_vendorstore::Session as Record;

use super::failure::{self, Failed};
use super::start::stopped;
use super::topic::ResumePayload;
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
                // A closed row takes no further write.
                if !identity.closed_unproved {
                    if let Err(failed) = self.settle_waiting(&identity.session_id).await {
                        let line = format!("settling a held vendor session failed session_id={}", identity.session_id);
                        self.log(LogLevel::Warn, &format!("{line} error_code={}", failed.code));
                    }
                }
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

    /// Ends the process of a resume that was refused and whose stop was not proved, and keeps
    /// what stays in doubt. The row cannot say it: the close left it with a proved stop, which
    /// never turns unknown again. So this is memory only, and a restart of the host forgets it.
    pub(super) async fn hold_refused(&self, info: &Record) {
        let recorded = Recorded {
            session_id: &info.id,
            pid: info.process_pid,
            start_token: &info.process_start_token,
            scope_unit: &info.process_scope_unit,
        };
        if let Some(doubt) = self.reap_recorded(recorded).await {
            self.registry().refused.insert(info.id.clone(), doubt);
            // No row changes: without this a subscriber offers Resume until its next read.
            self.publish_resume_block(info);
        }
    }

    /// Clearing a hold needs no event of its own: only the install of a resume clears one, and
    /// the states of that run follow.
    fn publish_resume_block(&self, info: &Record) {
        let Some(topic) = self.topic.get() else { return };
        let block = self.resume_block(info);
        let resume_block = if stopped(&info.state) { block } else { "" };
        topic.publish_resume(&ResumePayload { session_id: &info.id, resumable: block.is_empty(), resume_block });
    }

    /// The refusal of a resume while the previous process is in doubt. A restart of the host
    /// looks at a recorded process again, but would merely forget the one of a refused resume:
    /// there the user is asked to end it first.
    pub(super) fn unproved(&self, state: StopState, session: &str) -> Failed {
        let message = match state {
            StopState::Leftover => failure::RESUME_REQUIRED,
            _ if self.registry().refused.contains_key(session) => failure::RESUME_REFUSED_UNPROVED,
            _ => failure::RESUME_UNPROVED,
        };
        Failed::user(Code::VendorSessionState, message)
    }

    pub(super) fn forget_doubt(&self, session: &str) {
        self.registry().refused.remove(session);
        self.doubts().remove(session);
    }

    pub(super) fn stop_state(&self, info: &Record) -> StopState {
        // Of a refused resume, which the row says nothing about.
        match self.registry().refused.get(&info.id) {
            Some(Doubt::LeaderGone) => return StopState::Leftover,
            Some(Doubt::Unconfirmed) => return StopState::Unproved,
            None => {}
        }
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

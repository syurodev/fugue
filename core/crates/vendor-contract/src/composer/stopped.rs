//! What the banner and the composer say about a session whose process has stopped.

use crate::port::CloseReason;
use crate::state::SessionState;

/// The hint of a quiet stop.
pub const QUIET_STOP_HINT: &str = "Paused \u{b7} sending resumes this session";
/// The hint while resuming.
pub const RESUMING_HINT: &str = "Resuming this session\u{2026}";

/// The line above a composer whose session only Resume continues: something of the old process may still run.
pub const RESUME_ONLY_LOCKED: &str = "Press Resume to continue this session.";
/// What the banner of such a session says to do.
pub const RESUME_ONLY_NEXT: &str = "The previous process has ended, but something it started may still be running. \
     Press Resume to continue the same conversation. No earlier turn runs again.";

/// The host's record of a stopped session.
#[derive(Debug, Clone, Default)]
#[allow(missing_docs)]
pub struct StoppedSession {
    pub state: String,
    pub close_reason: String,
    pub resumable: bool,
    pub resume_block: String,
    pub last_turn_unknown: bool,
    pub exit_code: Option<i64>,
    pub display_name: String,
}

/// The banner text.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct StoppedNotice {
    pub title: &'static str,
    pub reason: String,
    pub next: &'static str,
    /// False for a quiet stop, which Send resumes without a word.
    pub needs_banner: bool,
}

/// The line above a composer that cannot send.
pub fn locked_text(block: &str) -> &'static str {
    match block {
        "no_handle" => "This session cannot continue: the vendor reported no session id. Start a new session above.",
        "vendor_cannot" => "This session cannot continue: this vendor cannot resume. Start a new session above.",
        "stop_unproved" => "Restart the Fugue host, then resume this session above.",
        _ => "This session cannot continue. Start a new session above.",
    }
}

fn blocked_next(block: &str) -> &'static str {
    match block {
        "no_handle" => "The vendor has not reported a session id for this session, so it cannot be resumed. Start a new session.",
        "vendor_cannot" => "This vendor cannot resume a session. Start a new session.",
        "stop_unproved" => "The previous process may still be running on this conversation. Restart the Fugue host, then Resume.",
        _ => "This session cannot be resumed. Start a new session.",
    }
}

/// Whether the state is one whose process is gone.
pub fn is_stopped_state(state: &str) -> bool {
    state == SessionState::Detached.as_str() || state == SessionState::Closed.as_str()
}

/// Whether Send resumes: not for a team member's session, which follows orchestration.
pub fn send_resumes(resumable: bool, session_id: &str, team_id: &str, lead_session_id: &str) -> bool {
    resumable && (team_id.is_empty() || lead_session_id == session_id)
}

fn closed_reason(s: &StoppedSession) -> String {
    if s.close_reason == CloseReason::VendorExit.as_str() {
        if let Some(code) = s.exit_code {
            let label = if s.display_name.is_empty() { "The vendor" } else { &s.display_name };
            return format!("{label} exited (code {code}).");
        }
    }
    match s.close_reason.as_str() {
        "user_request" => "You closed this session.",
        "vendor_exit" => "The vendor process exited on its own.",
        "host_stop" => "The Fugue host stopped this session.",
        "actor_failure" => "The session stopped after an internal error.",
        _ => "This session is closed.",
    }
    .to_owned()
}

/// The quiet stops show nothing, because Send resumes them.
fn needs_banner(s: &StoppedSession) -> bool {
    if !s.resume_block.is_empty() || s.last_turn_unknown || s.state == SessionState::Detached.as_str() {
        return true;
    }
    match s.close_reason.as_str() {
        "host_stop" | "user_request" => false,
        "vendor_exit" => s.exit_code != Some(0),
        _ => true,
    }
}

/// The banner of a stopped session.
pub fn stopped_notice(s: &StoppedSession) -> StoppedNotice {
    let (title, mut reason) = if s.state == SessionState::Closed.as_str() {
        ("Session closed", closed_reason(s))
    } else {
        ("Session detached", "The host restarted while this session ran.".to_owned())
    };
    if s.last_turn_unknown {
        reason.push_str(" The last turn may not have finished.");
    }
    let next = if s.resumable {
        "Send or Resume continues the same conversation with the vendor's own resume. No earlier turn runs again."
    } else {
        blocked_next(&s.resume_block)
    };
    StoppedNotice { title, reason, next, needs_banner: needs_banner(s) }
}

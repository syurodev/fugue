//! Purpose: the approval, selection, question and action requests of one host incarnation: what was
//! asked, who decided what, the session grants and the one-use receipts. The Rust port of
//! `internal/interaction`, stricter than it
//! (docs/adr/0015-core-interactions-stricter.md). Everything is in memory; a restart or a vault
//! lock leaves nothing that could allow anything.
//! Owner: interaction (FUG-623).
//! Callers: `fugue-approvalcard` and the host services. The services authorize the caller: this
//! crate trusts whoever calls [`Owner::answer`].
//!
//! Nothing here allows by itself. A request that is unanswered, expired, cancelled, replaced,
//! malformed or unknown ends in a state no caller may read as permission. What a request holds
//! (commands, prompts, answers) is content: no `Debug` or error of this crate prints it.

mod answer;
mod fold;
mod key;
mod owner;
mod policy;
mod receipt;
mod session;
mod spec;
mod state;
mod types;

pub use fold::fold_title;
pub use key::{native_operation_key, vendor_operation_key};
pub use owner::{Config, Event, Owner, Resolved};
pub use policy::{decide, ApprovalMode, Call, Confirm, Descriptor, RiskLevel, TagPolicy, Verdict};
pub use receipt::Receipt;
pub use types::{Answer, Binding, Choice, Decision, Kind, Outcome, Question, Resolution, Spec, Ticket};

use std::time::Duration;

/// The time since boot, suspended time included: the clock of [`Config::uptime`], which setting
/// the wall clock does not move.
pub fn since_boot() -> Duration {
    #[cfg(target_os = "linux")]
    let clock = rustix::time::ClockId::Boottime;
    // On macOS the monotonic clock runs through sleep.
    #[cfg(not(target_os = "linux"))]
    let clock = rustix::time::ClockId::Monotonic;
    let now = rustix::time::clock_gettime(clock);
    Duration::new(now.tv_sec.unsigned_abs(), u32::try_from(now.tv_nsec).unwrap_or_default())
}

/// The most bytes of all the content of one request.
pub const MAX_REQUEST_BYTES: usize = 512 * 1024;
/// The most bytes of the content of all requests that wait. It keeps a list of them, with their
/// cards, inside the response budget.
pub const MAX_PENDING_BYTES: usize = 3 * 1024 * 1024;
/// And of one session's, so that it cannot keep the others from asking.
pub const MAX_PENDING_BYTES_PER_SESSION: usize = MAX_PENDING_BYTES / 2;
/// The most bytes of content kept in all; past it the oldest resolved request goes first.
pub const MAX_KEPT_BYTES: usize = 16 * 1024 * 1024;
/// The most bytes of the summary of a request.
pub const MAX_SUMMARY_BYTES: usize = 2 * 1024;
/// The most bytes of the tool input a relayed confirm carries.
pub const MAX_RELAYED_DETAIL_BYTES: usize = 256 * 1024;
/// The most bytes of the body, a question, a header, an option label or its description.
pub const MAX_PROMPT_BYTES: usize = 8 * 1024;
/// The most bytes of an identifier: of a request, a session, a turn, a tool, an option.
pub const MAX_ID_BYTES: usize = 1024;
/// The most bytes of the free text of an answer.
pub const MAX_ANSWER_BYTES: usize = 16 * 1024;
/// The most bytes of a secret answer.
pub const MAX_SECRET_ANSWER_BYTES: usize = 64 * 1024;
/// The most bytes of the note of a denial.
pub const MAX_NOTE_BYTES: usize = 4 * 1024;
/// The most options of a request or of one question.
pub const MAX_OPTIONS: usize = 20;
/// The most questions of one request.
pub const MAX_QUESTIONS: usize = 20;
/// The most bytes of the risk word of a request.
pub const MAX_RISK_BYTES: usize = 32;
/// The most bytes of the description of a grant's scope.
pub const MAX_GRANT_LABEL_BYTES: usize = 256;
/// Open requests of Fugue's own tools per session: the tools of a session run one at a time.
pub const MAX_PENDING_NATIVE_PER_SESSION: usize = 1;
/// Open [`Kind::Action`] requests per session. Counted apart from the cards of Fugue's tools, so
/// that neither keeps the other from being asked.
pub const MAX_PENDING_ACTIONS_PER_SESSION: usize = 1;
/// Open vendor requests per session, so that one session cannot take every slot of the host.
pub const MAX_PENDING_RELAYED_PER_SESSION: usize = 32;
/// Open requests of every kind per host.
pub const MAX_PENDING_PER_HOST: usize = 64;
/// Resolved requests kept to be read back; past it the oldest goes first.
pub const MAX_RESOLVED: usize = 256;
/// Session grants kept; past it a new one is not recorded, and the tool asks again.
pub const MAX_GRANTS: usize = 1024;
/// Sessions whose last cancelled turn is remembered.
pub const MAX_CANCELLED_TURNS: usize = 1024;
/// How long a resolved request is kept.
pub const RESOLVED_RETENTION: Duration = Duration::from_secs(10 * 60);

#[cfg(test)]
mod tests;

//! What Enter does in a session's composer.

use crate::attachment::is_invisible;
use crate::state::{SessionState, WaitingReason};

/// The most prompts the host holds for one session while a turn runs.
pub const MAX_QUEUED_PROMPTS: usize = 10;
const QUEUE_PREVIEW_CHARS: usize = 160;

/// What Enter does with the typed text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum EnterAction {
    Send,
    Steer,
    Queue,
    Blocked,
}

impl EnterAction {
    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Send => "send",
            Self::Steer => "steer",
            Self::Queue => "queue",
            Self::Blocked => "blocked",
        }
    }
}

/// The inputs of the Enter rule.
#[derive(Debug, Clone, Default)]
#[allow(missing_docs)]
pub struct ComposerFacts {
    pub state: String,
    pub waiting_reason: String,
    pub steer: bool,
    pub stopped: bool,
    pub send_resumes: bool,
    pub locked_text: String,
    pub queued: usize,
}

/// The action and, for a blocked composer, the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct EnterDecision {
    pub action: EnterAction,
    pub reason: String,
}

fn take(action: EnterAction) -> EnterDecision {
    EnterDecision { action, reason: String::new() }
}

fn blocked(reason: impl Into<String>) -> EnterDecision {
    EnterDecision { action: EnterAction::Blocked, reason: reason.into() }
}

fn queue_or_block(queued: usize) -> EnterDecision {
    if queued >= MAX_QUEUED_PROMPTS {
        return blocked(format!("You can queue at most {MAX_QUEUED_PROMPTS} messages while a turn is running."));
    }
    take(EnterAction::Queue)
}

/// A stopped session sends (which resumes it) or is locked; a running turn is steered or queued.
pub fn decide_enter(facts: &ComposerFacts) -> EnterDecision {
    if facts.stopped {
        return if facts.send_resumes { take(EnterAction::Send) } else { blocked(facts.locked_text.clone()) };
    }
    match SessionState::parse(&facts.state) {
        Some(SessionState::Ready) => take(EnterAction::Send),
        Some(SessionState::Running) if facts.steer => take(EnterAction::Steer),
        Some(SessionState::AwaitingApproval) if facts.steer => blocked("Waiting for your approval. Answer it in the Inbox, then send."),
        Some(SessionState::Running | SessionState::AwaitingApproval) => queue_or_block(facts.queued),
        Some(SessionState::Starting) => blocked("The session is starting. Send once it is ready."),
        Some(SessionState::Waiting) => blocked(match WaitingReason::parse(&facts.waiting_reason) {
            Some(WaitingReason::VaultLocked) => "The vault is locked. Unlock it to continue.",
            Some(WaitingReason::Quota) => "The session waits for the vendor's quota to reset.",
            Some(WaitingReason::Capacity) => "The session waits for the vendor to have capacity.",
            None => "The session is waiting. Try again in a moment.",
        }),
        _ => blocked("The session is waiting. Try again in a moment."),
    }
}

/// The one-line label of a queued prompt, or the attachment count when there is no text.
pub fn queue_preview(text: &str, attachments: usize) -> String {
    let words: Vec<String> = text.split_whitespace().map(|w| w.chars().filter(|&c| !is_invisible(c)).collect()).collect();
    let collapsed = words.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return if attachments == 1 { "[1 attachment]".to_owned() } else { format!("[{attachments} attachments]") };
    }
    if collapsed.chars().count() > QUEUE_PREVIEW_CHARS {
        return collapsed.chars().take(QUEUE_PREVIEW_CHARS - 1).collect::<String>() + "\u{2026}";
    }
    collapsed
}

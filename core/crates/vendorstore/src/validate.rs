//! What may be persisted. The vendor runtime owns the state transitions; these are the invariants
//! of persistence only.

use fugue_platform::errcode::Error;
use fugue_platform::ids::is_uuid;
use fugue_vault::sealing::MAX_PAYLOAD_PLAINTEXT_BYTES;

use crate::error::invalid;
use crate::types::{Event, Item, Session};

const EVENT_TYPES: [&str; 12] = [
    "VendorSessionStarted",
    "VendorSessionStateChanged",
    "VendorTurnStarted",
    "TranscriptItemRecorded",
    "TranscriptItemUpdated",
    "ApprovalRequested",
    "ApprovalDecided",
    "VendorTurnEnded",
    "UsageObserved",
    "QuotaObserved",
    "VendorProcessExited",
    "VendorSessionClosed",
];
const STATES: [&str; 7] = ["starting", "ready", "running", "awaiting_approval", "waiting", "detached", "closed"];
const WAITING_REASONS: [&str; 3] = ["vault_locked", "quota", "capacity"];
const OUTCOMES: [&str; 4] = ["completed", "interrupted", "failed", "unknown"];
const APPROVAL_MODES: [&str; 4] = ["plan", "ask", "auto", "full"];
const TOOL_STATUSES: [&str; 6] = ["pending", "running", "succeeded", "failed", "denied", "unknown"];
/// Of a message steered into a turn: not yet taken by the vendor, never to be, or not known.
const MESSAGE_STATUSES: [&str; 3] = ["awaiting_vendor", "not_delivered", "delivery_unknown"];
const TURN_DIFF_STATUSES: [&str; 4] = ["complete", "partial", "unavailable", "expired"];
const MAX_TITLE_CHARS: usize = 256;
const MAX_PERMISSION_MODE_BYTES: usize = 64;

pub(crate) fn approval_mode(mode: &str) -> Result<(), Error> {
    require(APPROVAL_MODES.contains(&mode), "invalid approval mode")
}

fn require(holds: bool, message: &'static str) -> Result<(), Error> {
    if holds {
        Ok(())
    } else {
        Err(invalid(message))
    }
}

/// The process identity: a PID with its start token, and a unit only when there is a process.
fn process(pid: i64, start_token: &str, scope_unit: &str) -> Result<(), Error> {
    require(pid >= 0 && (pid == 0 || !start_token.is_empty()), "process start token required")?;
    require(pid != 0 || (start_token.is_empty() && scope_unit.is_empty()), "process identity without a PID")
}

/// Checks an event and settles the state a close implies.
pub(crate) fn event(event: &mut Event) -> Result<(), Error> {
    process(event.process_pid, &event.process_start_token, &event.process_scope_unit)?;
    if event.kind == "VendorSessionClosed" {
        "closed".clone_into(&mut event.state);
    }
    require(EVENT_TYPES.contains(&event.kind.as_str()), "invalid event type")?;
    turn(event)?;
    state(&event.kind, &event.state, &event.waiting_reason, &event.stop_proof)?;
    if let Some(item) = &event.item {
        item_event(&event.kind, item)?;
    }
    let movable = event.kind == "TranscriptItemUpdated" && event.item.as_ref().is_some_and(|item| item.kind == "user_message");
    require(!event.moves || movable, "only an update of a user message moves it")?;
    permission_mode(&event.permission_mode)?;
    let fits = event.plaintexts().all(|data| data.len() <= MAX_PAYLOAD_PLAINTEXT_BYTES);
    require(fits, "payload limit exceeded")?;
    title(event.title.reveal())
}

fn turn(event: &Event) -> Result<(), Error> {
    let origin = event.turn_origin.as_str();
    require(matches!(origin, "" | "fugue" | "vendor"), "unknown turn origin")?;
    require(origin.is_empty() || event.kind == "VendorTurnStarted", "turn origin only valid when starting a turn")?;
    require(origin != "vendor" || event.turn_id.strip_prefix("vendor-").is_some_and(is_uuid), "vendor turn ID must contain a UUID")?;
    let ends = event.kind == "VendorTurnEnded";
    require(!(ends || event.kind == "VendorTurnStarted") || !event.turn_id.is_empty(), "turn ID required")?;
    let outcome = event.outcome.as_str();
    require(!ends || !outcome.is_empty(), "turn outcome required")?;
    require(outcome.is_empty() || OUTCOMES.contains(&outcome), "unknown turn outcome")?;
    require(outcome != "failed" || !event.failure_code.is_empty(), "failure code required")
}

fn state(kind: &str, state: &str, waiting_reason: &str, stop_proof: &str) -> Result<(), Error> {
    require(state.is_empty() || STATES.contains(&state), "unknown session state")?;
    require(state == "waiting" || waiting_reason.is_empty(), "waiting reason without waiting state")?;
    require(state != "waiting" || WAITING_REASONS.contains(&waiting_reason), "unknown waiting reason")?;
    require(kind != "VendorSessionClosed" || matches!(stop_proof, "proved" | "unknown"), "invalid stop proof")
}

fn permission_mode(mode: &str) -> Result<(), Error> {
    let plain = mode.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_/".contains(&byte));
    require(plain && mode.len() <= MAX_PERMISSION_MODE_BYTES, "permission mode is invalid")
}

/// One plain line within the cap the adapters sanitise to.
fn title(title: &str) -> Result<(), Error> {
    let plain = title.chars().count() <= MAX_TITLE_CHARS && !title.chars().any(char::is_control);
    require(plain, "session title is invalid")
}

/// Checks a new session and fills in the default approval mode.
pub(crate) fn session(session: &mut Session) -> Result<(), Error> {
    process(session.process_pid, &session.process_start_token, &session.process_scope_unit)?;
    if session.approval_mode.is_empty() {
        "auto".clone_into(&mut session.approval_mode);
    }
    require(
        APPROVAL_MODES.contains(&session.approval_mode.as_str()) && session.policy_revision == 0 && session.last_sequence == 0,
        "invalid initial policy",
    )?;
    require(!session.state.is_empty(), "session state required")?;
    let kind = if session.state == "closed" { "VendorSessionClosed" } else { "VendorSessionStarted" };
    state(kind, &session.state, &session.waiting_reason, &session.stop_proof)?;
    let identity = [&session.id, &session.vendor, &session.account_id, &session.role];
    require(identity.iter().all(|field| !field.is_empty()), "invalid session")
}

fn item_event(kind: &str, item: &Item) -> Result<(), Error> {
    require(kind != "TranscriptItemRecorded" || item.revision == 0, "new item revision must be zero")?;
    require(kind != "TranscriptItemUpdated" || item.revision >= 1, "expected item revision required")?;
    require(!item.id.is_empty() && !item.turn_id.is_empty(), "item identity required")?;
    item_metadata(item)
}

/// The metadata fields each item kind may set, besides the common ones.
fn fields_of(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "user_message" => &["status"],
        "assistant_message" => &["model", "status", "task_id"],
        "reasoning" => &["reasoning_state", "status", "task_id"],
        "tool_call" => &["tool", "status", "exit_code", "duration_millis", "worker_id", "task_id", "resumes"],
        "file_change" => &["change_kind", "lines_added", "lines_removed", "task_id"],
        "approval" => &["request_kind", "decision", "decider", "receipt"],
        "plan" => &["step_count", "current_step"],
        "subagent" => &["status", "task_id", "tool", "step_count", "duration_millis", "background", "model", "report_sent"],
        "command" => &["source"],
        "team_proposal" => &["proposal_id", "agent_count", "decision"],
        "task_link" => &["task_id", "agent", "status"],
        "usage" => &["input_tokens", "output_tokens", "cache_tokens", "cost"],
        "quota" => &["account", "window", "used", "reset_at"],
        "notice" => &["level", "code", "finding_count", "finding_files", "scan_incomplete", "resumes"],
        "turn_diff" => {
            &["status", "files_added", "files_modified", "files_deleted", "files_renamed", "lines_added", "lines_removed", "overlapped"]
        }
        _ => return None,
    })
}

const COMMON_FIELDS: [&str; 5] = ["origin", "content_truncated", "raw_truncated", "original_content_bytes", "original_raw_bytes"];

fn item_metadata(item: &Item) -> Result<(), Error> {
    let allowed = fields_of(&item.kind).ok_or_else(|| invalid("unknown transcript kind"))?;
    let metadata = &item.metadata;
    let enums: [(&str, &[&str]); 6] = [
        (&metadata.origin, &["user", "lead", "fugue", "vendor"]),
        (&metadata.reasoning_state, &["plain", "summary", "redacted"]),
        (&metadata.change_kind, &["add", "modify", "delete", "rename"]),
        (&metadata.decider, &["user", "policy", "lead"]),
        (&metadata.source, &["vendor", "fugue"]),
        (&metadata.level, &["info", "warning", "error"]),
    ];
    require(enums.iter().all(|(value, known)| value.is_empty() || known.contains(value)), "invalid item metadata enum")?;
    let status = metadata.status.as_str();
    let known = |statuses: &[&str]| status.is_empty() || statuses.contains(&status);
    require(item.kind != "turn_diff" || known(&TURN_DIFF_STATUSES), "invalid turn diff status")?;
    require(item.kind != "tool_call" || known(&TOOL_STATUSES), "invalid tool status")?;
    require(item.kind != "user_message" || known(&MESSAGE_STATUSES), "invalid message status")?;
    // The Go store sets no status on these and reads none.
    require(!matches!(item.kind.as_str(), "assistant_message" | "reasoning") || known(&["cut_off"]), "invalid answer status")?;
    require(metadata.original_content_bytes >= 0 && metadata.original_raw_bytes >= 0, "original bytes cannot be negative")?;
    require(
        metadata.content_truncated == (metadata.original_content_bytes > 0),
        "content truncation flag must match original content bytes",
    )?;
    require(metadata.raw_truncated == (metadata.original_raw_bytes > 0), "raw truncation flag must match original raw bytes")?;
    let belongs = metadata.fields().all(|(name, value)| value.is_zero() || COMMON_FIELDS.contains(&name) || allowed.contains(&name));
    require(belongs, "metadata field does not belong to item kind")
}

//! The plan, the notice, the origin of a message and the chips of a row.

use super::item::*;
use super::labels::*;
use super::project::ProjectOptions;
use crate::item::{Kind, MESSAGE_CUT_OFF, MESSAGE_DELIVERY_UNKNOWN, MESSAGE_NOT_DELIVERED, MESSAGE_WAITING};
use crate::text::{opaque_debug, prefix};

/// The most bytes of one plan step.
const PLAN_STEP_TEXT_CAP: usize = 1 << 10;
/// The most bytes of one notice.
const NOTICE_TEXT_CAP: usize = 4 << 10;
/// The most digits of a repeat count.
const COUNT_DIGITS_CAP: usize = 9;
/// The most steps one plan row carries; the rest is counted.
const PLAN_STEP_CAP: usize = 100;

pub(crate) const LEVEL_ERROR: &str = "error";
pub(crate) const CODE_CHANGE_DONE: &str = "code_change_published";
pub(crate) const CODE_COMPACTED: &str = "compacted";
pub(crate) const CODE_COMPACT_FAILED: &str = "compact_failed";
const CODE_UNSUPPORTED: &str = "unsupported_event";
const CODE_ANSWER_UNACKED: &str = "answer_unacknowledged";

/// One step of a plan row.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct PlanStep {
    pub text: String,
    /// `pending`, `in_progress` or `completed`.
    pub state: &'static str,
    pub state_label: &'static str,
}

/// A plan as a row, its steps in the vendor's order. Step text is content: a locked item carries none.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct PlanSummary {
    pub title: &'static str,
    pub steps: Vec<PlanStep>,
    /// How many steps the cap left out; `note` says so.
    pub omitted: i64,
    pub note: String,
    pub locked: bool,
    pub locked_label: &'static str,
}

/// A host or vendor notice as a row. Text is content: a locked item carries none.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct NoticeSummary {
    /// `info`, `warning` or `danger`.
    pub level: &'static str,
    pub text: String,
    /// How many times an unsupported event repeated; 0 when it did not.
    pub count: i64,
    pub count_label: String,
    /// The row carries a Stop control that interrupts the turn.
    pub stop: bool,
    pub stop_label: &'static str,
    pub locked: bool,
    pub locked_label: &'static str,
}

/// A small read-only tag on a row.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct RowChip {
    /// `worker`, `quota_heavy`, `waiting`, `not_delivered` or `cut_off`.
    pub kind: &'static str,
    pub label: String,
    pub tooltip: String,
}

opaque_debug!(PlanStep, PlanSummary, NoticeSummary, RowChip);

/// Cuts text to `limit` bytes on a character and marks the cut.
fn cap_text(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    format!("{}\u{2026}", prefix(text, limit))
}

/// One stored step: the vendor's own state prefix wins, else its place against the current step
/// (1-based; 0 is none, so every step is pending).
fn parse_plan_step(raw: &str, index: i64, current: i64) -> PlanStep {
    const PREFIXES: [(&str, &str); 4] =
        [("[completed] ", "completed"), ("[done] ", "completed"), ("[in_progress] ", "in_progress"), ("[pending] ", "pending")];
    let mut label = raw.trim();
    let mut state = "pending";
    if let Some((rest, prefixed)) = PREFIXES.iter().find_map(|(mark, state)| label.strip_prefix(mark).map(|rest| (rest, state))) {
        (label, state) = (rest.trim(), prefixed);
    } else if current > 0 && index <= current {
        state = if index < current { "completed" } else { "in_progress" };
    }
    let state_label = match state {
        "completed" => "done",
        "in_progress" => "in progress",
        _ => "pending",
    };
    PlanStep { text: cap_text(label, PLAN_STEP_TEXT_CAP), state, state_label }
}

pub(crate) fn summarize_plan(item: &RowItem) -> PlanSummary {
    let mut summary = PlanSummary { title: "Plan", ..PlanSummary::default() };
    if item.locked {
        (summary.locked, summary.locked_label) = (true, LABEL_LOCKED);
        return summary;
    }
    // The stored list of the plan: the view's steps, else the lines of its text.
    let text = item.view.text.trim();
    let raw: Box<dyn Iterator<Item = &str>> = if !item.view.steps.is_empty() {
        Box::new(item.view.steps.iter().map(String::as_str))
    } else if text.is_empty() {
        Box::new(std::iter::empty())
    } else {
        Box::new(text.split('\n'))
    };
    let mut total = 0usize;
    for (step, index) in raw.zip(1i64..) {
        total += 1;
        if total <= PLAN_STEP_CAP {
            summary.steps.push(parse_plan_step(step, index, item.meta.current_step));
        }
    }
    let omitted = total - summary.steps.len();
    if omitted > 0 {
        summary.omitted = i64::try_from(omitted).unwrap_or(i64::MAX);
        summary.note = format!("Showing the first {PLAN_STEP_CAP} of {total} steps.");
    }
    summary
}

/// `text ×N`, the repeat mark of an unsupported event.
fn repeat_count(text: &str) -> Option<(&str, i64)> {
    let (head, digits) = text.rsplit_once('\u{d7}')?;
    let event = head.strip_suffix([' ', '\t', '\n', '\r', '\u{c}'])?;
    if digits.is_empty() || digits.len() > COUNT_DIGITS_CAP || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // The mark is on one line: the pattern's `.` stops at a newline.
    let count: i64 = digits.parse().ok()?;
    (count > 0 && !event.contains('\n')).then_some((event, count))
}

pub(crate) fn summarize_notice(item: &RowItem) -> NoticeSummary {
    let unacked = item.meta.code == CODE_ANSWER_UNACKED;
    let level = match item.meta.level.as_str() {
        _ if unacked => "warning",
        LEVEL_ERROR => "danger",
        "warning" => "warning",
        _ => "info",
    };
    let mut summary = NoticeSummary { level, ..NoticeSummary::default() };
    if unacked {
        (summary.stop, summary.stop_label) = (true, "Stop");
    }
    if item.locked {
        (summary.locked, summary.locked_label) = (true, LABEL_LOCKED);
        return summary;
    }
    let text = item.view.text.trim();
    summary.text = cap_text(&first(&[text, &item.meta.code, "Notice"]), NOTICE_TEXT_CAP);
    if item.meta.code != CODE_UNSUPPORTED || text.is_empty() {
        return summary;
    }
    let mut event = text;
    if let Some((head, count)) = repeat_count(text) {
        event = head;
        (summary.count, summary.count_label) = (count, format!("\u{d7}{count}"));
    }
    summary.text = cap_text(&format!("Unsupported event: {}", event.trim()), NOTICE_TEXT_CAP);
    summary
}

/// The header of a user message that did not come from the user: the message's own origin, else its
/// turn's.
pub(crate) fn origin_label(item: &RowItem) -> &'static str {
    if item.kind != Kind::UserMessage {
        return "";
    }
    match first(&[&item.meta.origin, &item.turn_origin]).as_str() {
        "lead" => "From lead",
        "fugue" => "Fugue",
        _ => "",
    }
}

/// A canonical UUID. The id began as untrusted vendor wire data, so anything else gets no label.
fn is_worker_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() })
}

/// Whether the first word of the prompt is `/` and exactly one of the names: the vendor reads a
/// command only there.
fn multi_agent_command(names: &[String], text: &str) -> bool {
    let word = text.split_whitespace().next().unwrap_or("");
    word.strip_prefix('/').is_some_and(|name| names.iter().any(|candidate| candidate == name))
}

pub(crate) fn row_chips(item: &RowItem, options: &ProjectOptions) -> Vec<RowChip> {
    let mut chips = Vec::new();
    if item.kind == Kind::ToolCall && is_worker_id(&item.meta.worker_id) {
        let id = item.meta.worker_id.to_ascii_lowercase();
        let short = id.get(..8).unwrap_or("");
        chips.push(RowChip { kind: "worker", label: format!("agy worker {short}"), tooltip: format!("agy worker {id}") });
    }
    // Said also while the vault is locked: it is no content.
    let delivery = match (item.kind, item.meta.status.as_str()) {
        (Kind::UserMessage, MESSAGE_WAITING) => Some(("waiting", "Waiting", "Claude takes this message at the next break in its work.")),
        (Kind::UserMessage, MESSAGE_NOT_DELIVERED) => Some(("not_delivered", "Not delivered", "Claude did not get this message.")),
        (Kind::UserMessage, MESSAGE_DELIVERY_UNKNOWN) => {
            Some(("not_delivered", "Maybe not delivered", "Claude may not have got this message."))
        }
        (Kind::AssistantMessage | Kind::Reasoning, MESSAGE_CUT_OFF) => {
            Some(("cut_off", "Cut off", "The session ended before this was finished."))
        }
        _ => None,
    };
    if let Some((kind, label, tooltip)) = delivery {
        chips.push(RowChip { kind, label: label.to_string(), tooltip: tooltip.to_string() });
    }
    if item.kind == Kind::UserMessage && !item.locked && multi_agent_command(&options.multi_agent_commands, &item.view.text) {
        chips.push(RowChip {
            kind: "quota_heavy",
            label: "Quota heavy".to_string(),
            tooltip: "This command runs several model calls in one session and can use a lot of your agy quota.".to_string(),
        });
    }
    chips
}

/// The collapsible line of the actions nested under a subagent.
pub(crate) fn nested_label(count: usize) -> String {
    if count == 1 {
        return "1 nested action".to_string();
    }
    format!("{count} nested actions")
}

/// Whether the subagent works in the foreground, is queued or streams: a run that waits for the user
/// keeps its nested actions closed.
pub(crate) fn open_nested(item: &RowItem) -> bool {
    matches!(item.meta.status.as_str(), STATUS_RUNNING | STATUS_PENDING) || item.streaming
}

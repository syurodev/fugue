//! The presentation of one item: what the row says and which controls it has. It is computed from
//! the item alone, so it is the same in a page, a group and a live update.

use super::extras::RowChip;
use super::item::*;
use super::kinds::{summarize_hook, RowDetail};
use super::labels::*;
use super::phase::{subagent_phase, subagent_status_line, Phase};
use super::tool::{classify_tool, command_title, parse_tool_input, ToolInput};
use crate::annotate::TextAnnotations;
use crate::item::Kind;
use crate::text::opaque_debug;

const ACTION_INBOX: &str = "Open inbox";
const ACTION_ANSWER: &str = "Answer";
const RUNNING_RESULT: &str = "running\u{2026}";

/// What the row of one item says.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct RowSpec {
    pub verb: &'static str,
    pub label: String,
    pub path: String,
    pub lines: String,
    pub query: String,
    pub dir: String,
    pub command: String,
    pub url: String,
    pub tool: String,
    pub added: i64,
    pub removed: i64,
    pub warning: bool,
    pub action: &'static str,
    pub object: String,
    pub result: String,
    pub result_danger: bool,
    pub running: bool,
    pub opens: bool,
    pub status_line: String,
    pub tally: i64,
    pub hidden: bool,
    pub detail: RowDetail,
    /// The wording of the two states of opening the row; set only when the row opens.
    pub detail_loading: &'static str,
    pub detail_failed: &'static str,
    /// What the host read in the text of a user or assistant message.
    pub annotations: Option<TextAnnotations>,
    /// The header of a user message from the team lead or from the app.
    pub origin_label: &'static str,
    pub chips: Vec<RowChip>,
    /// The files sent with a user message.
    // The Go vectors have no such field.
    #[cfg_attr(test, serde(skip))]
    pub attachments: Vec<RowAttachment>,
    /// The control facts of a running tool or subagent.
    pub task_id: String,
    pub can_stop: bool,
    pub can_background: bool,
    /// The subagent run a press on the row opens: the one a `SendMessage` row brought back, or the row's own when the
    /// run sent its report as a message. Empty when there is none or it is not found.
    #[cfg_attr(test, serde(rename = "resumed_run_id"))]
    pub resumed_run_id: String,
}

opaque_debug!(RowSpec);

/// Whether the item waits for the user.
fn is_waiting(item: &RowItem) -> bool {
    item.kind == Kind::Approval || item.kind == Kind::ToolCall && (!item.meta.request_kind.is_empty() || item.meta.status == STATUS_WAITING)
}

fn with_verb(verb: &'static str, running: bool) -> RowSpec {
    RowSpec { verb, label: verb_label(verb, running).to_string(), ..RowSpec::default() }
}

/// A tool step in progress. Messages and thoughts stream, and a notice (a hook run, a compaction)
/// is not a tool step: none of them is "the step".
pub(crate) fn is_running_step(item: &RowItem) -> bool {
    !matches!(item.kind, Kind::AssistantMessage | Kind::Reasoning | Kind::UserMessage | Kind::Notice) && item.is_running()
}

/// Reads one work item as a row: the verb, the object, the right-hand cell and whether it opens.
pub fn inspect_row(item: &RowItem) -> RowSpec {
    let mut spec = inspect_verb(item);
    spec.running = item.is_running();
    if item.meta.status == STATUS_UNKNOWN && !spec.running {
        // Nothing waits for an answer to it either.
        (spec.label, spec.warning, spec.action) = (LABEL_NO_RESULT.to_string(), false, "");
    }
    spec.object = first(&[&spec.path, &spec.query, &spec.command, &spec.url, &spec.dir, &spec.tool, &item.view.title]);
    (spec.result, spec.result_danger) = result_text(item);
    if let Some((line, danger)) = subagent_status_line(item) {
        spec.result.clone_from(&line);
        (spec.status_line, spec.result_danger) = (line, danger);
    }
    spec.opens = has_details(item, &spec);
    apply_task_control(item, &mut spec);
    spec
}

/// Whether Stop and Background may show on a running row; the client also needs the session's
/// capability. A row that waits for the user is not a task to control, and a subagent already in the
/// background cannot be sent there again.
fn apply_task_control(item: &RowItem, spec: &mut RowSpec) {
    if !spec.running || !spec.action.is_empty() || !is_running_step(item) {
        return;
    }
    spec.task_id.clone_from(&item.meta.task_id);
    spec.can_stop = !item.meta.task_id.is_empty();
    spec.can_background = subagent_phase(item) != Some(Phase::Background);
}

fn inspect_verb(item: &RowItem) -> RowSpec {
    if item.kind == Kind::Notice && item.meta.code == CODE_HOOK {
        return RowSpec { query: summarize_hook(item).name, ..with_verb(VERB_HOOK, false) };
    }
    let running = item.is_running();
    let input = parse_tool_input(&item.view.input);
    if is_waiting(item) {
        return inspect_waiting(item, &input);
    }
    match item.kind {
        Kind::FileChange => inspect_file_change(item, &input, running),
        Kind::Subagent => {
            // The host sends the subagent's description as the plain input and its type as the title.
            let plain = if item.view.input.trim().starts_with('{') { "" } else { item.view.input.as_str() };
            let query = first(&[&input.description, plain, &item.view.title, "subagent"]);
            RowSpec { query, ..with_verb(VERB_SUBAGENT, running) }
        }
        Kind::Plan => RowSpec { query: item.view.title.clone(), ..with_verb(VERB_PLAN, running) },
        Kind::Command => terminal_spec(item, &input.command, &item.view.title, running),
        _ => inspect_tool(item, &input, running),
    }
}

fn inspect_waiting(item: &RowItem, input: &ToolInput) -> RowSpec {
    let question = item.meta.request_kind == "question";
    let decided = !item.meta.decision.is_empty();
    let (verb, mut label, mut action) = if question {
        (VERB_QUESTION, "Asked you".to_string(), ACTION_ANSWER)
    } else {
        (VERB_APPROVAL, "Waiting for approval".to_string(), ACTION_INBOX)
    };
    if decided {
        action = "";
        label = if question { "Answered".to_string() } else { format!("Approval ({})", item.meta.decision) };
    }
    let query = first(&[&item.view.title, &input.command, &input.description, &input.pattern, &item.view.text, &item.meta.request_kind]);
    RowSpec { verb, label, warning: !decided, action, query, ..RowSpec::default() }
}

fn inspect_file_change(item: &RowItem, input: &ToolInput, running: bool) -> RowSpec {
    // A large diff is summed up under its `diff --git` line, which is no path.
    let header = item.view.files.first().map_or("", |file| file.header.as_str());
    let header = if header.starts_with("diff --git ") { "" } else { header };
    let path = first(&[header, &input.file_path, &item.view.title]);
    let (verb, added, removed) = match crate::text::lower(&item.meta.change_kind).as_str() {
        "add" | "create" | "created" => (VERB_CREATED, item.meta.lines_added, 0),
        "delete" | "deleted" | "remove" => (VERB_DELETED, 0, item.meta.lines_removed),
        _ => (VERB_EDITED, item.meta.lines_added, item.meta.lines_removed),
    };
    RowSpec { path, added, removed, ..with_verb(verb, running) }
}

fn inspect_tool(item: &RowItem, input: &ToolInput, running: bool) -> RowSpec {
    if let Some(own) = super::own::own_tool(item) {
        return RowSpec { label: own.label.to_string(), query: own.object, ..with_verb(VERB_CALLED, running) };
    }
    let verb = classify_tool(&item.meta.tool);
    let mut spec = with_verb(verb, running);
    match verb {
        VERB_READ => {
            spec.path = first(&[&input.file_path, &item.view.title]);
            spec.lines = line_range(input);
        }
        // A created file only adds, a deleted one only removes.
        VERB_CREATED => (spec.path, spec.added) = (input.file_path.clone(), item.meta.lines_added),
        VERB_DELETED => (spec.path, spec.removed) = (input.file_path.clone(), item.meta.lines_removed),
        VERB_EDITED => {
            spec.path.clone_from(&input.file_path);
            (spec.added, spec.removed) = (item.meta.lines_added, item.meta.lines_removed);
        }
        VERB_RAN => return terminal_spec(item, &input.command, "", running),
        // The object of the tools that look something up: a folder, a query, a page, a task.
        VERB_LISTED => spec.dir = first(&[&input.file_path, &input.directory, "."]),
        VERB_WEB => spec.query.clone_from(&input.pattern),
        VERB_SEARCHED => {
            spec.query.clone_from(&input.pattern);
            spec.dir = first(&[&input.directory, &input.file_path]);
        }
        VERB_FETCHED => spec.url.clone_from(&input.url),
        VERB_SUBAGENT => spec.query = first(&[&input.description, &item.view.title, "subagent"]),
        VERB_PLAN => spec.query = first(&[&input.description, &item.view.title, "plan"]),
        _ => spec.tool = first(&[&item.meta.tool, &item.view.title, "tool"]),
    }
    spec
}

fn line_range(input: &ToolInput) -> String {
    match (input.start_line, input.end_line) {
        (..=0, _) => String::new(),
        (start, end) if end > start => format!("{start}-{end}"),
        (start, _) => start.to_string(),
    }
}

fn terminal_spec(item: &RowItem, command: &str, fallback: &str, running: bool) -> RowSpec {
    let command = first(&[command, fallback, &item.view.title, &item.meta.tool]);
    RowSpec { query: command_title(&command), command, ..with_verb(VERB_RAN, running) }
}

/// The right-hand cell: "running…" while it runs, a short result when done (the exit code only when
/// it is not zero).
fn result_text(item: &RowItem) -> (String, bool) {
    let meta = &item.meta;
    if matches!(meta.status.as_str(), STATUS_RUNNING | STATUS_PENDING) || item.streaming {
        return (RUNNING_RESULT.to_string(), false);
    }
    let failed_exit = meta.exit_code.filter(|&code| code != 0).map(|code| format!("exit {code}"));
    match (meta.status.as_str(), failed_exit) {
        (STATUS_DENIED, _) => (STATUS_DENIED.to_string(), false),
        (_, Some(exit)) => (exit, true),
        (STATUS_FAILED, None) => (first(&[&meta.code, STATUS_FAILED]), true),
        (_, None) if meta.duration_millis > 0 => (format_duration(meta.duration_millis), false),
        (_, None) => (String::new(), false),
    }
}

/// Whether the row has something to open.
fn has_details(item: &RowItem, spec: &RowSpec) -> bool {
    if spec.warning || spec.verb == VERB_DELETED || spec.verb == VERB_PLAN {
        return false;
    }
    // A subagent opens only to its report; the description it was given is the row itself.
    if spec.verb == VERB_SUBAGENT {
        return !item.view.text.is_empty();
    }
    // A view cut so short that it holds no text still has a body to open.
    !item.view.text.is_empty() || !item.view.input.is_empty() || !spec.command.is_empty() || item.view.truncated
}

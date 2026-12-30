//! The projection's input: the few fields of a stored item that carry meaning, copied from the stored
//! metadata and the redacted display view; and the wording of numbers every row shares.

use std::time::SystemTime;

use crate::item::{records, Kind};
use crate::text::opaque_debug;
use crate::view::FileSummary;

records! {
    /// The metadata the projection reads. `origin` is who wrote a user message, `current_step` the
    /// 1-based step of a plan in progress (0 for none).
    RowMeta {
        tool: String,
        status: String,
        change_kind: String,
        request_kind: String,
        decision: String,
        code: String,
        level: String,
        reasoning_state: String,
        task_id: String,
        model: String,
        resumes: String,
        report_sent: String,
        exit_code: Option<i64>,
        duration_millis: i64,
        lines_added: i64,
        lines_removed: i64,
        step_count: i64,
        input_tokens: i64,
        output_tokens: i64,
        files_added: i64,
        files_modified: i64,
        files_deleted: i64,
        files_renamed: i64,
        background: bool,
        overlapped: bool,
        origin: String,
        worker_id: String,
        current_step: i64,
    }
    /// The redacted name, event and result of one hook run.
    RowHook { name: String, event: String, outcome: String, exit_code: i64, answered: bool }
    /// One file of a user message as its row names it: `kind` is image, pdf or text, `readable` that its bytes
    /// can be read. One sent by its path has `path`, and its kind is file or folder.
    RowAttachment { name: String, kind: String, size_label: String, readable: bool, path: String }
    /// The display view the projection reads; `truncated` and `omitted_bytes` are the cut the view
    /// already made of its text.
    RowView {
        text: String,
        title: String,
        input: String,
        prompt: String,
        link: String,
        #[cfg_attr(test, serde(deserialize_with = "crate::tests::files"))]
        files: Vec<FileSummary>,
        steps: Vec<String>,
        hook: Option<RowHook>,
        exit_code: Option<i64>,
        truncated: bool,
        omitted_bytes: i64,
        attachments: Vec<RowAttachment>,
    }
    /// One stored item at its latest revision. `streaming` is true while the host holds a live delta
    /// for it; the view then is the delta's.
    RowItem {
        id: String,
        turn_id: String,
        turn_origin: String,
        #[cfg_attr(test, serde(deserialize_with = "crate::tests::kind"))]
        kind: Kind,
        sequence: u64,
        revision: u64,
        #[cfg_attr(test, serde(deserialize_with = "crate::tests::go_time"))]
        created_at: Option<SystemTime>,
        #[cfg_attr(test, serde(deserialize_with = "crate::tests::go_time"))]
        updated_at: Option<SystemTime>,
        streaming: bool,
        locked: bool,
        meta: RowMeta,
        view: RowView,
    }
}

opaque_debug!(RowMeta, RowHook, RowAttachment, RowView, RowItem);

/// Item statuses the projection reads.
pub(crate) const STATUS_RUNNING: &str = "running";
pub(crate) const STATUS_PENDING: &str = "pending";
pub(crate) const STATUS_WAITING: &str = "waiting";
pub(crate) const STATUS_FAILED: &str = "failed";
pub(crate) const STATUS_DENIED: &str = "denied";
pub(crate) const STATUS_SUCCEEDED: &str = "succeeded";
/// The process that ran it ended before saying how it went.
pub(crate) const STATUS_UNKNOWN: &str = "unknown";
pub(crate) const CODE_HOOK: &str = "hook";

impl RowItem {
    /// Still working: streaming, running, pending or waiting. The row label, the group header and the
    /// controls all read this one test.
    pub fn is_running(&self) -> bool {
        matches!(self.meta.status.as_str(), STATUS_RUNNING | STATUS_PENDING | STATUS_WAITING) || self.streaming
    }
}

/// The first value that is not blank, trimmed; empty when there is none.
pub(crate) fn first(values: &[&str]) -> String {
    values.iter().map(|value| value.trim()).find(|value| !value.is_empty()).unwrap_or("").to_string()
}

/// The first value that is not empty; empty when there is none.
pub(crate) fn first_non_empty(values: &[&str]) -> String {
    values.iter().find(|value| !value.is_empty()).copied().unwrap_or("").to_string()
}

/// Every run of whitespace as one space.
pub(crate) fn one_line(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ")
}

/// The parts that are not empty, joined.
pub(crate) fn join_non_empty(parts: &[&str], separator: &str) -> String {
    let kept: Vec<&str> = parts.iter().copied().filter(|part| !part.is_empty()).collect();
    kept.join(separator)
}

/// The wording of a duration: `850ms`, `12s`, `2m 5s`.
pub fn format_duration(millis: i64) -> String {
    if millis < 1000 {
        return format!("{}ms", millis.max(1));
    }
    let seconds = millis.saturating_add(500) / 1000;
    if seconds < 60 {
        return format!("{seconds}s");
    }
    format!("{}m {}s", seconds / 60, seconds % 60)
}

/// One decimal, without a trailing `.0`.
pub(crate) fn trim_tenth(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map(str::to_string).unwrap_or(text)
}

/// The wording of a token count: `950`, `27.5k`, `1.2M`.
pub fn format_token_count(tokens: i64) -> String {
    match tokens {
        ..=0 => "0".to_string(),
        1_000_000.. => format!("{}M", trim_tenth(tokens as f64 / 1_000_000.0)),
        1000.. => format!("{}k", trim_tenth(tokens as f64 / 1000.0)),
        _ => tokens.to_string(),
    }
}

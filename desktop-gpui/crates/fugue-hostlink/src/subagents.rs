//! Subagent list, run transcript paging, and wording types from `TranscriptService` (FUG-555).
//!
//! All text, labels, empty states, and status lines come from the host (`TranscriptSubagentWording`,
//! `TranscriptSubagentRun`, `TranscriptNowBar`); this module only bounds sizes and validates ids.

use super::accounts::RpcFailure;
use super::error::LinkError;
use super::pb::transcript::{
    TranscriptNowBar, TranscriptRowItem, TranscriptRowRecord, TranscriptSubagentAvatar, TranscriptSubagentRowsRequest,
    TranscriptSubagentRowsResponse, TranscriptSubagentRun, TranscriptSubagentWording, TranscriptSubagentsRequest,
    TranscriptSubagentsResponse,
};
use super::rows::{MAX_ID_BYTES, MAX_ITEMS, MAX_ROWS, MAX_TEXT_BYTES, MAX_WINDOW_TEXT_BYTES};

/// Maximum number of subagent runs accepted in a single `TranscriptSubagents` answer.
pub const MAX_SUBAGENT_RUNS: usize = 512;

/// Host-supplied wording for the Subagents slot and detail view (ADR 0004 decision 3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubagentWording {
    pub title: String,
    pub back_label: String,
    pub empty_title: String,
    pub empty_description: String,
    pub prompt_label: String,
    pub model_prefix: String,
    pub final_report_label: String,
    pub empty_running_title: String,
    pub empty_running_description: String,
    pub empty_idle_title: String,
    pub empty_idle_description: String,
    pub running_label: String,
    pub background_label: String,
    pub stop_label: String,
    pub jump_to_latest_label: String,
}

impl From<TranscriptSubagentWording> for SubagentWording {
    fn from(pb: TranscriptSubagentWording) -> Self {
        Self {
            title: pb.title,
            back_label: pb.back_label,
            empty_title: pb.empty_title,
            empty_description: pb.empty_description,
            prompt_label: pb.prompt_label,
            model_prefix: pb.model_prefix,
            final_report_label: pb.final_report_label,
            empty_running_title: pb.empty_running_title,
            empty_running_description: pb.empty_running_description,
            empty_idle_title: pb.empty_idle_title,
            empty_idle_description: pb.empty_idle_description,
            running_label: pb.running_label,
            background_label: pb.background_label,
            stop_label: pb.stop_label,
            jump_to_latest_label: pb.jump_to_latest_label,
        }
    }
}

impl SubagentWording {
    /// True when the host supplied any wording field.
    pub fn is_empty(&self) -> bool {
        self.title.is_empty() && self.back_label.is_empty() && self.empty_title.is_empty()
    }
}

/// The step a running subagent is currently on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubagentNowBar {
    pub mode: String,
    pub warning: bool,
    pub label: String,
    pub object: String,
    pub more: i64,
    pub tooltip: String,
    pub more_label: String,
}

impl From<TranscriptNowBar> for SubagentNowBar {
    fn from(pb: TranscriptNowBar) -> Self {
        Self {
            mode: pb.mode,
            warning: pb.warning,
            label: pb.label,
            object: pb.object,
            more: pb.more,
            tooltip: pb.tooltip,
            more_label: pb.more_label,
        }
    }
}

/// Avatar presentation of a subagent run in the composer header button.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubagentAvatar {
    pub initial: String,
    pub tint: i32,
    pub status: String,
}

impl From<TranscriptSubagentAvatar> for SubagentAvatar {
    fn from(pb: TranscriptSubagentAvatar) -> Self {
        Self { initial: pb.initial, tint: pb.tint, status: pb.status }
    }
}

/// One subagent run in the list or detail header.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubagentRun {
    pub id: String,
    pub task_id: String,
    pub title: String,
    pub prompt: String,
    pub output: String,
    pub phase: String,
    pub status_line: String,
    pub danger: bool,
    pub step_count: i64,
    pub duration_millis: i64,
    pub active_tool: String,
    pub background: bool,
    pub running_step_ids: Vec<String>,
    pub child_item_ids: Vec<String>,
    pub now: Option<SubagentNowBar>,
    pub avatar: SubagentAvatar,
    pub phase_label: String,
    /// The host's name of who runs it: the vendor and its model, or the vendor alone.
    pub agent_label: String,
}

impl SubagentRun {
    /// True while the subagent is still running (foreground or background).
    pub fn is_active(&self) -> bool {
        matches!(self.phase.as_str(), "running" | "background")
    }

    /// Wipes sensitive content fields when the vault locks.
    pub fn clear_content(&mut self) {
        self.prompt.clear();
        self.output.clear();
        self.active_tool.clear();
        self.now = None;
    }
}

impl From<TranscriptSubagentRun> for SubagentRun {
    fn from(pb: TranscriptSubagentRun) -> Self {
        Self {
            id: pb.id,
            task_id: pb.task_id,
            title: pb.title,
            prompt: pb.prompt,
            output: pb.output,
            phase: pb.phase,
            status_line: pb.status_line,
            danger: pb.danger,
            step_count: pb.step_count,
            duration_millis: pb.duration_millis,
            active_tool: pb.active_tool,
            background: pb.background,
            running_step_ids: pb.running_step_ids,
            child_item_ids: pb.child_item_ids,
            now: pb.now.map(SubagentNowBar::from),
            avatar: pb.avatar.map(SubagentAvatar::from).unwrap_or_default(),
            phase_label: pb.phase_label,
            agent_label: pb.agent_label,
        }
    }
}

/// The full answer to `TranscriptSubagents`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubagentList {
    pub runs: Vec<SubagentRun>,
    pub total: i64,
    pub active_count: i64,
    pub failed_count: i64,
    pub headline: String,
    pub tooltip: String,
    pub aria_label: String,
    pub overflow: i64,
    pub overflow_label: String,
    pub wording: SubagentWording,
}

impl TryFrom<TranscriptSubagentsResponse> for SubagentList {
    type Error = LinkError;

    fn try_from(response: TranscriptSubagentsResponse) -> Result<Self, LinkError> {
        if response.runs.len() > MAX_SUBAGENT_RUNS {
            return Err(LinkError::Protocol("a subagent list is larger than the host returns"));
        }
        if response.runs.iter().any(|r| r.id.len() > MAX_ID_BYTES || r.task_id.len() > MAX_ID_BYTES) {
            return Err(LinkError::Protocol("a subagent run names an id that is too long"));
        }
        Ok(Self {
            runs: response.runs.into_iter().map(SubagentRun::from).collect(),
            total: response.total,
            active_count: response.active_count,
            failed_count: response.failed_count,
            headline: response.headline,
            tooltip: response.tooltip,
            aria_label: response.aria_label,
            overflow: response.overflow,
            overflow_label: response.overflow_label,
            wording: response.wording.map(SubagentWording::from).unwrap_or_default(),
        })
    }
}

/// One page of a subagent run's transcript rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubagentRowsPage {
    pub rows: Vec<TranscriptRowRecord>,
    pub items: Vec<TranscriptRowItem>,
    pub has_more: bool,
    pub next_before_sequence: u64,
    pub wording: SubagentWording,
}

impl TryFrom<TranscriptSubagentRowsResponse> for SubagentRowsPage {
    type Error = LinkError;

    fn try_from(response: TranscriptSubagentRowsResponse) -> Result<Self, LinkError> {
        if response.rows.len() > MAX_ROWS || response.items.len() > MAX_ITEMS {
            return Err(LinkError::Protocol("a subagent rows page is larger than the host projects"));
        }
        let too_long = |id: &str| id.len() > MAX_ID_BYTES;
        if response.items.iter().any(|item| too_long(&item.item_id)) || response.rows.iter().any(|row| too_long(&row.key)) {
            return Err(LinkError::Protocol("a subagent rows page names an id that is too long"));
        }
        let mut text_bytes = 0usize;
        for message in response.items.iter().filter_map(|item| item.message.as_ref()) {
            if message.text.len() > MAX_TEXT_BYTES {
                return Err(LinkError::Protocol("a subagent rows page carries a message text that is too long"));
            }
            text_bytes += message.text.len();
        }
        if text_bytes > MAX_WINDOW_TEXT_BYTES {
            return Err(LinkError::Protocol("a subagent rows page carries more message text than the host budgets"));
        }
        Ok(Self {
            rows: response.rows,
            items: response.items,
            has_more: response.has_more,
            next_before_sequence: u64::try_from(response.next_before_sequence).unwrap_or(0),
            wording: response.wording.map(SubagentWording::from).unwrap_or_default(),
        })
    }
}

pub(crate) fn list_request(session_id: &str) -> Result<TranscriptSubagentsRequest, LinkError> {
    if session_id.len() > MAX_ID_BYTES {
        return Err(LinkError::Protocol("a session id is too long"));
    }
    Ok(TranscriptSubagentsRequest { session_id: session_id.to_owned(), background_fallback_count: 0 })
}

pub(crate) fn rows_request(
    session_id: &str,
    subagent_item_id: &str,
    before_sequence: u64,
) -> Result<TranscriptSubagentRowsRequest, LinkError> {
    if session_id.len() > MAX_ID_BYTES || subagent_item_id.len() > MAX_ID_BYTES {
        return Err(LinkError::Protocol("an id is too long"));
    }
    Ok(TranscriptSubagentRowsRequest {
        session_id: session_id.to_owned(),
        subagent_item_id: subagent_item_id.to_owned(),
        before_sequence: i64::try_from(before_sequence).map_err(|_| LinkError::Protocol("a sequence does not fit"))?,
        limit: 0,
    })
}

/// Commands the store sends to fetch subagent lists and transcript pages.
pub enum SubagentsCommand {
    List { session_id: String, tag: u64 },
    Rows { session_id: String, subagent_item_id: String, before_sequence: u64, tag: u64 },
}

/// Answers sent back from the link thread.
pub enum SubagentsUpdate {
    List { session_id: String, tag: u64, result: Result<Box<SubagentList>, RpcFailure> },
    Rows { session_id: String, subagent_item_id: String, before_sequence: u64, tag: u64, result: Result<Box<SubagentRowsPage>, RpcFailure> },
}

#[cfg(test)]
#[path = "subagents_tests.rs"]
mod tests;

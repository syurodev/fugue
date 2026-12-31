//! The host's wording of the Subagents slot: the client draws these strings as given.

use crate::row::TEXT_RUNNING;

/// Every fixed text of the Subagents slot and of one run's transcript.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub struct SubagentWording {
    pub title: &'static str,
    pub back_label: &'static str,
    pub empty_title: &'static str,
    pub empty_description: &'static str,
    pub prompt_label: &'static str,
    pub model_prefix: &'static str,
    pub final_report_label: &'static str,
    pub empty_running_title: &'static str,
    pub empty_running_description: &'static str,
    pub empty_idle_title: &'static str,
    pub empty_idle_description: &'static str,
    /// Neither this nor `empty_running_description` is drawn since FUG-711; both stay on the wire.
    pub running_label: &'static str,
    pub background_label: &'static str,
    pub stop_label: &'static str,
    pub jump_to_latest_label: &'static str,
}

/// The wording of the slot.
pub const SUBAGENT_WORDING: SubagentWording = SubagentWording {
    title: "Subagents",
    back_label: "Back to subagents",
    empty_title: "No subagents yet",
    empty_description: "Subagents spawned by this session will appear here with their progress and transcript.",
    prompt_label: "Prompt",
    model_prefix: "Model",
    final_report_label: "Final report",
    empty_running_title: "Subagent is running",
    empty_running_description: "Nested tool calls and output will appear here as the vendor reports them.",
    empty_idle_title: "No transcript steps recorded",
    empty_idle_description: "This vendor did not report nested steps or text output for this subagent.",
    running_label: TEXT_RUNNING,
    background_label: "Running in background",
    stop_label: "Stop subagent",
    jump_to_latest_label: "Jump to latest",
};

/// `+N running`, the steps in progress besides the one shown; empty for none.
pub(super) fn more_running_label(more: i64) -> String {
    if more <= 0 {
        return String::new();
    }
    format!("+{more} running")
}

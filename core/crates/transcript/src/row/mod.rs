//! The row projection: the host decides how stored transcript items read as rows, so a client only
//! draws.

mod extras;
mod footer;
mod group;
mod item;
mod kinds;
mod labels;
mod message;
mod own;
mod phase;
mod project;
mod report;
mod resume;
mod spec;
mod tool;
mod turn;

pub use extras::{NoticeSummary, PlanStep, PlanSummary, RowChip};
pub use footer::turn_that_runs;
pub use item::{format_duration, format_token_count, RowAttachment, RowHook, RowItem, RowMeta, RowView};
pub use kinds::{
    is_empty_reasoning, summarize_hook, CodeChangeSummary, CompactedSummary, HookSummary, ReasoningSummary, RowDetail, TurnDiffSummary,
    VendorExitSummary,
};
pub use labels::summary_label;
pub use message::{MessageText, MESSAGE_TEXT_BUDGET, MESSAGE_TEXT_CAP};
pub use phase::{subagent_phase, Phase};
pub use project::{project, Group, GroupEntry, ItemRef, ProjectOptions, Projection, Row};
pub use report::ReportSummary;
pub use spec::{inspect_row, RowSpec};
pub use tool::{command_title, tool_file};

pub(crate) use item::{first, first_non_empty, one_line};
pub(crate) use labels::{
    LABEL_THINKING, TEXT_RUNNING, VERB_CREATED, VERB_EDITED, VERB_FETCHED, VERB_LISTED, VERB_RAN, VERB_SEARCHED, VERB_SUBAGENT,
};
pub(crate) use own::own_tool;
pub(crate) use phase::{plural, subagent_status_line};
pub(crate) use project::{ROW_ASSISTANT, ROW_EMPTY, ROW_LIVE, ROW_MODEL, ROW_PROMPT, ROW_REPORT};
pub(crate) use resume::MAX_HEADLINE;
pub(crate) use spec::is_running_step;
#[cfg(test)]
pub(crate) use tool::classify_tool;
pub(crate) use tool::{is_digit, is_letter, parse_tool_input};

//! The row of what another agent sent to the session, a subagent's report or a message, and what the row of a run
//! says when it sent its report so. The text of such a row is not in it: it is read when the row is opened.

use std::collections::HashMap;

use super::item::{first, join_non_empty, RowItem};
use super::labels::{LABEL_LOCKED, LABEL_OPEN_RUN, LABEL_REPORT_SENT};
use super::spec::RowSpec;
use crate::item::{Kind, NOTICE_AGENT_MESSAGE_LOST, NOTICE_SUBAGENT_REPORT, NOTICE_SUBAGENT_REPORT_LOST};
use crate::text::opaque_debug;

const REPORT_LOST: &str = "A subagent's report was not kept because the vault was locked.";
const MESSAGE_LOST: &str = "An agent's message was not kept because the vault was locked.";

/// What another agent sent. Its text and sender are the agent's own: untrusted, drawn as plain text.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct ReportSummary {
    pub title: &'static str,
    /// Which agent; empty when it did not say.
    pub sender: String,
    /// The subagent item of the sender, which a client opens; empty when it is not known.
    pub run_id: String,
    pub open_label: &'static str,
    pub locked: bool,
    pub locked_label: &'static str,
}

opaque_debug!(ReportSummary);

pub(crate) fn summarize_report(item: &RowItem) -> ReportSummary {
    let run_id = item.meta.resumes.clone();
    let title = match item.meta.code.as_str() {
        NOTICE_SUBAGENT_REPORT_LOST => REPORT_LOST,
        NOTICE_AGENT_MESSAGE_LOST => MESSAGE_LOST,
        NOTICE_SUBAGENT_REPORT => "Subagent report",
        _ if run_id.is_empty() => "Agent message",
        _ => "Subagent message",
    };
    let open_label = if run_id.is_empty() { "" } else { LABEL_OPEN_RUN };
    let mut summary = ReportSummary { title, run_id, open_label, ..ReportSummary::default() };
    if matches!(title, REPORT_LOST | MESSAGE_LOST) {
        return summary;
    }
    if item.locked {
        (summary.locked, summary.locked_label) = (true, LABEL_LOCKED);
    } else {
        summary.sender = item.view.title.trim().to_owned();
    }
    summary
}

/// The row of a run that sent its report as a message says so and opens the run, where the report is read; it does
/// not open to the text a second time. It goes by what the run's item holds alone, never by what else a window has.
pub(crate) fn refer_to_reports(items: &[RowItem], specs: &mut HashMap<String, RowSpec>) {
    for item in items.iter().filter(|item| item.kind == Kind::Subagent && !item.meta.report_sent.is_empty()) {
        let Some(spec) = specs.get_mut(&item.id) else { continue };
        spec.opens = false;
        spec.resumed_run_id.clone_from(&item.id);
        let cell = first(&[&spec.status_line, &spec.result]);
        spec.status_line = join_non_empty(&[&cell, LABEL_REPORT_SENT], " \u{b7} ");
    }
}

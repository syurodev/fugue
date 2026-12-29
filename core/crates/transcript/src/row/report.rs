//! The row of what another agent sent to the session, a subagent's report or a message, and the one place its text
//! stands: a report that such a row holds is not opened a second time on the row of its subagent.

use std::collections::{HashMap, HashSet};

use super::item::{first, join_non_empty, RowItem};
use super::labels::{LABEL_LOCKED, LABEL_OPEN_RUN, LABEL_REPORT_BELOW};
use super::spec::RowSpec;
use crate::item::{Kind, NOTICE_AGENT_MESSAGE, NOTICE_SUBAGENT_REPORT};
use crate::text::{opaque_debug, prefix};

/// The most bytes of a report or a message that its row carries.
const REPORT_TEXT_CAP: usize = 16 << 10;

/// What another agent sent. Its text is the agent's own: untrusted, drawn as plain text, closed until asked for.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct ReportSummary {
    pub title: &'static str,
    /// Which agent; empty when it did not say.
    pub sender: String,
    pub text: String,
    /// What is said under a cut text.
    pub note: &'static str,
    /// The subagent item of the sender, which a client opens; empty when it is not known.
    pub run_id: String,
    pub open_label: &'static str,
    pub locked: bool,
    pub locked_label: &'static str,
}

opaque_debug!(ReportSummary);

fn is_from_agent(item: &RowItem) -> bool {
    item.kind == Kind::Notice && matches!(item.meta.code.as_str(), NOTICE_SUBAGENT_REPORT | NOTICE_AGENT_MESSAGE)
}

pub(crate) fn summarize_report(item: &RowItem) -> ReportSummary {
    let run_id = item.meta.resumes.clone();
    let title = if item.meta.code == NOTICE_SUBAGENT_REPORT {
        "Subagent report"
    } else if run_id.is_empty() {
        "Agent message"
    } else {
        "Subagent message"
    };
    let open_label = if run_id.is_empty() { "" } else { LABEL_OPEN_RUN };
    let mut summary = ReportSummary { title, run_id, open_label, ..ReportSummary::default() };
    if item.locked {
        (summary.locked, summary.locked_label) = (true, LABEL_LOCKED);
        return summary;
    }
    summary.sender = item.view.title.trim().to_owned();
    let text = item.view.text.trim();
    summary.text = prefix(text, REPORT_TEXT_CAP).to_owned();
    if summary.text.len() < text.len() || item.view.truncated {
        summary.note = "Cut here: the text is longer than a row shows.";
    }
    summary
}

/// The row of a subagent whose report stands on a row of its own says so and no longer opens to the same text.
pub(crate) fn refer_to_reports(items: &[RowItem], specs: &mut HashMap<String, RowSpec>) {
    let reports = items.iter().filter(|item| is_from_agent(item) && item.meta.code == NOTICE_SUBAGENT_REPORT);
    let shown: HashSet<&str> = reports.map(|item| item.view.text.trim()).filter(|text| !text.is_empty()).collect();
    if shown.is_empty() {
        return;
    }
    for item in items.iter().filter(|item| item.kind == Kind::Subagent && shown.contains(item.view.text.trim())) {
        let Some(spec) = specs.get_mut(&item.id) else { continue };
        spec.opens = false;
        let cell = first(&[&spec.status_line, &spec.result]);
        spec.status_line = join_non_empty(&[&cell, LABEL_REPORT_BELOW], " \u{b7} ");
    }
}

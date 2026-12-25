//! The Transcript view of one run, through the lead's own projection: the prompt as a user message, a
//! model line, the children grouped as the lead's are, the final report when it adds something, and
//! the live dots while the run works.

use std::collections::HashMap;
use std::sync::Arc;

use super::view::{child_model, SubagentRun, SubagentsView};
use crate::item::Kind;
use crate::row::{
    project, ProjectOptions, Projection, Row, RowItem, ROW_ASSISTANT, ROW_EMPTY, ROW_LIVE, ROW_MODEL, ROW_PROMPT, ROW_REPORT,
};
use crate::time::Zone;

/// Which part of a run's transcript a page holds. The default is the whole run.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct SubagentPage {
    /// A page older than the newest: it ends before the report and the live dots.
    pub older: bool,
    /// Older children were left out: the page starts after the prompt and the model line.
    pub more: bool,
}

/// The children a run's transcript shows: messages with no text are left out, and each child is
/// detached from the task so it projects as a row of its own.
fn body_of(children: &[&RowItem]) -> Vec<RowItem> {
    children
        .iter()
        .filter(|child| child.kind != Kind::AssistantMessage || !child.view.text.trim().is_empty())
        .map(|&child| {
            let mut detached = child.clone();
            detached.meta.task_id.clear();
            detached
        })
        .collect()
}

fn head_rows(run: &SubagentRun, children: &[&RowItem]) -> Vec<Row> {
    let mut rows = Vec::new();
    if !run.prompt.trim().is_empty() {
        let key = format!("prompt:{}", run.id);
        rows.push(Row { key, row_type: ROW_PROMPT, text: run.prompt.clone(), ..Row::default() });
    }
    let label = if run.model.is_empty() { child_model(children) } else { run.model.clone() };
    if !label.is_empty() {
        rows.push(Row { key: format!("model:{}", run.id), row_type: ROW_MODEL, label, ..Row::default() });
    }
    rows
}

/// The report, the live dots and the empty row that close a subagent transcript.
fn tail_rows(run: &SubagentRun, body: &[Row], texts: &HashMap<&str, &str>) -> Vec<Row> {
    let report = run.output.trim();
    let last = body.iter().rev().find(|row| row.row_type == ROW_ASSISTANT);
    let said = last.and_then(|row| texts.get(row.item_id.as_str())).map_or("", |text| text.trim());
    let has_report = !report.is_empty() && report != said;
    let mut rows = Vec::new();
    if has_report {
        let key = format!("report:{}", run.id);
        rows.push(Row { key, row_type: ROW_REPORT, text: run.output.clone(), ..Row::default() });
    }
    let active = run.phase.is_active();
    if body.is_empty() && !has_report {
        rows.push(Row { key: format!("empty:{}", run.id), row_type: ROW_EMPTY, active, ..Row::default() });
    } else if active {
        rows.push(Row { key: format!("live:{}", run.id), row_type: ROW_LIVE, ..Row::default() });
    }
    rows
}

impl SubagentsView<'_> {
    /// The Transcript view of the run `run_id`; `None` when the run is not in the view.
    pub fn transcript(&self, run_id: &str, zone: Option<Arc<dyn Zone>>, page: SubagentPage) -> Option<Projection> {
        let run = self.runs.iter().rev().find(|run| run.id == run_id)?;
        let children = self.children_by_run.get(run_id).map_or(&[][..], Vec::as_slice);
        let body = body_of(children);
        let options = ProjectOptions { running: run.phase.is_active(), no_footers: true, zone, ..ProjectOptions::default() };
        let mut inner = project(&body, &options);
        let mut inner_rows = std::mem::take(&mut inner.rows);
        // A group opens by itself only when it has a failed call and none running.
        for group in inner_rows.iter_mut().filter_map(|row| row.group.as_mut()) {
            group.open_by_default = !group.running && group.failed > 0;
        }
        let texts: HashMap<&str, &str> = body.iter().map(|item| (item.id.as_str(), item.view.text.as_str())).collect();
        let tail = if page.older { Vec::new() } else { tail_rows(run, &inner_rows, &texts) };
        inner.rows = if page.more { Vec::new() } else { head_rows(run, children) };
        inner.rows.extend(inner_rows);
        inner.rows.extend(tail);
        Some(inner)
    }
}

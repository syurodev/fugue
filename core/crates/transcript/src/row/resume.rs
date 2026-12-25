//! The row of a `SendMessage` that brought an ended subagent back: it names that run, shows the state
//! it is in now and carries its id, so a client can open it. The link is the id the vendor adapter
//! recorded on the call.

use std::collections::HashMap;

use super::item::{one_line, RowItem};
use super::phase::{subagent_phase, subagent_status_line, Phase};
use super::spec::{inspect_row, RowSpec};
use crate::item::Kind;
use crate::text::first_chars;

/// The most characters of a run's name, which is the vendor's own text.
pub(crate) const MAX_HEADLINE: usize = 80;

/// Rewrites the rows of the calls that resumed a subagent found in the window or in `outside`. A call
/// whose run is not found, or is not a subagent, keeps reading as the plain call it is.
pub(crate) fn apply_resumed_runs(items: &[RowItem], specs: &mut HashMap<String, RowSpec>, outside: &HashMap<String, RowItem>) {
    let calls = || items.iter().filter(|item| item.kind == Kind::ToolCall && !item.meta.resumes.is_empty());
    if calls().next().is_none() {
        return;
    }
    let by_id: HashMap<&str, &RowItem> = items.iter().map(|item| (item.id.as_str(), item)).collect();
    for item in calls() {
        let id = item.meta.resumes.as_str();
        let run = by_id.get(id).copied().or_else(|| outside.get(id)).filter(|run| run.kind == Kind::Subagent);
        if let (Some(run), Some(spec)) = (run, specs.get_mut(&item.id)) {
            apply_resumed_run(spec, run);
        }
    }
}

fn apply_resumed_run(spec: &mut RowSpec, run: &RowItem) {
    let mut title = one_line(&inspect_row(run).query);
    if title.chars().count() > MAX_HEADLINE {
        title = format!("{}\u{2026}", first_chars(&title, MAX_HEADLINE - 1));
    }
    spec.resumed_run_id.clone_from(&run.id);
    spec.label = "Resumed subagent".to_string();
    spec.object.clone_from(&title);
    spec.query = title;
    let (line, danger) = subagent_status_line(run).unwrap_or_else(|| (subagent_phase(run).map_or("", Phase::label).to_string(), false));
    (spec.status_line, spec.result_danger) = (line, danger);
}

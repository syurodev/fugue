//! The inside of a work group: its entries, folds, header, running state and duration.

use std::collections::{HashMap, HashSet};

use super::extras::{nested_label, open_nested};
use super::item::{format_duration, RowItem, STATUS_FAILED, STATUS_UNKNOWN};
use super::labels::*;
use super::project::{parent_of, subagent_parents, Group, GroupEntry};
use super::spec::RowSpec;
use super::tool::command_title;
use crate::item::Kind;
use crate::time::millis_between;

/// How many neighbours of one verb fold into one line.
const SUMMARY_MIN_RUN: usize = 4;
/// What the adapter appends to a call's id for the file change the call made.
const FILE_CHANGE_SUFFIX: &str = "-file";

fn spec_of<'s>(specs: &'s HashMap<String, RowSpec>, id: &str) -> Option<&'s RowSpec> {
    specs.get(id)
}

/// Fills a group's entries, header, running state and duration, and the step badges of its
/// subagents.
pub(crate) fn finish_group(group: &mut Group, by_id: &HashMap<&str, &RowItem>, specs: &mut HashMap<String, RowSpec>) {
    let members: Vec<&RowItem> = group.item_ids.iter().filter_map(|id| by_id.get(id.as_str()).copied()).collect();
    group.entries = group_entries(&members, specs);
    group.running = members.iter().any(|item| item.is_running());
    let failed = members.iter().filter(|item| item.meta.status == STATUS_FAILED).count();
    group.failed = i64::try_from(failed).unwrap_or(i64::MAX);
    group.failed_label = failed_label(group.failed);
    group.duration_millis = worked_millis(&members);
    group.header = if group.running { current_step(&members, specs) } else { worked_label(group.duration_millis) };
    for entry in group.entries.iter_mut().filter(|entry| !entry.summary) {
        let Some(item) = by_id.get(entry.item_id.as_str()) else { continue };
        if !entry.children.is_empty() {
            // Nested actions of a running subagent are open: the run is the thing being watched.
            entry.nested_label = nested_label(entry.children.len());
            entry.nested_open_by_default = open_nested(item);
        }
        let Some(spec) = specs.get_mut(&entry.item_id) else { continue };
        if spec.verb != VERB_SUBAGENT || !spec.status_line.is_empty() {
            continue;
        }
        // A foreground run shows the steps it reports, or the nested items it has, whichever is more.
        let tally = i64::try_from(entry.children.len()).unwrap_or(i64::MAX).max(item.meta.step_count);
        if tally > 0 {
            spec.tally = tally;
        }
    }
}

/// Splits the items of a group into single lines and folds.
fn group_entries(items: &[&RowItem], specs: &HashMap<String, RowSpec>) -> Vec<GroupEntry> {
    let parents = subagent_parents(items, specs);
    let mut children: HashMap<&str, Vec<String>> = HashMap::new();
    let mut top: Vec<(&RowItem, &'static str)> = Vec::new();
    for &item in items {
        if let Some(parent) = parent_of(item, &parents) {
            children.entry(parent).or_default().push(item.id.clone());
            continue;
        }
        let verb = if item.kind == Kind::Reasoning { VERB_THOUGHT } else { spec_of(specs, &item.id).map_or("", |spec| spec.verb) };
        top.push((item, verb));
    }
    let mut out = Vec::new();
    for run in top.chunk_by(|a, b| a.1 == b.1) {
        append_run(&mut out, run, &mut children, specs);
    }
    out
}

/// Folds a run of one verb when it is long enough. Rows that wait for the user, carry nested subagent
/// work or name a resumed run stay visible.
fn append_run(
    out: &mut Vec<GroupEntry>,
    run: &[(&RowItem, &'static str)],
    children: &mut HashMap<&str, Vec<String>>,
    specs: &HashMap<String, RowSpec>,
) {
    let Some(&(start, verb)) = run.first() else { return };
    let nested = run.iter().any(|(item, _)| {
        children.contains_key(item.id.as_str()) || spec_of(specs, &item.id).is_some_and(|spec| !spec.resumed_run_id.is_empty())
    });
    let foldable = !matches!(verb, VERB_THOUGHT | VERB_APPROVAL | VERB_QUESTION);
    if foldable && run.len() >= SUMMARY_MIN_RUN && !nested {
        let mut label = summary_label(verb, i64::try_from(fold_count(verb, run, specs)).unwrap_or(i64::MAX));
        // The fold alone would say that all of them were done.
        let unanswered = run.iter().filter(|(item, _)| item.meta.status == STATUS_UNKNOWN).count();
        if unanswered > 0 {
            label = format!("{label}, {unanswered} with no result");
        }
        out.push(GroupEntry {
            key: format!("sum:{}", start.id),
            summary: true,
            verb,
            label,
            item_ids: run.iter().map(|(item, _)| item.id.clone()).collect(),
            ..GroupEntry::default()
        });
        return;
    }
    out.extend(run.iter().map(|(item, _)| GroupEntry {
        key: item.id.clone(),
        item_id: item.id.clone(),
        children: children.get(item.id.as_str()).cloned().unwrap_or_default(),
        ..GroupEntry::default()
    }));
}

/// What a fold of `verb` counts. A verb of files counts distinct files, and one edit is a call and
/// the change it made, so its two lines are one file; a line that names no file counts by its call.
/// Every other verb counts its lines.
fn fold_count(verb: &str, run: &[(&RowItem, &'static str)], specs: &HashMap<String, RowSpec>) -> usize {
    if !matches!(verb, VERB_READ | VERB_EDITED | VERB_CREATED | VERB_DELETED) {
        return run.len();
    }
    let call_of = |item: &RowItem| match item.id.strip_suffix(FILE_CHANGE_SUFFIX) {
        Some(call) if item.kind == Kind::FileChange => call.to_owned(),
        _ => item.id.clone(),
    };
    // The call's own line comes first and names the file as the call did.
    let mut paths: HashMap<String, &str> = HashMap::new();
    let mut calls: HashSet<String> = HashSet::new();
    for (item, _) in run {
        let call = call_of(item);
        calls.insert(call.clone());
        if let Some(spec) = spec_of(specs, &item.id).filter(|spec| !spec.path.is_empty()) {
            paths.entry(call).or_insert(&spec.path);
        }
    }
    let named: HashSet<&str> = paths.values().copied().collect();
    named.len() + calls.iter().filter(|call| !paths.contains_key(*call)).count()
}

/// The first item's start to the last item's end when the host gave times, else the sum of the tool
/// durations. Zero when the end is not known: a run that was lost is settled by a later host, at
/// its own time.
pub(crate) fn worked_millis(items: &[&RowItem]) -> i64 {
    if items.last().is_some_and(|item| item.meta.status == STATUS_UNKNOWN) {
        return 0;
    }
    let start = items.first().and_then(|item| item.created_at);
    let end = items.last().and_then(|item| item.updated_at);
    if let Some(wall) = start.zip(end).map(|(start, end)| millis_between(start, end)).filter(|&wall| wall > 0) {
        return wall;
    }
    items.iter().fold(0, |total, item| total.saturating_add(item.meta.duration_millis))
}

fn worked_label(millis: i64) -> String {
    if millis > 0 {
        return format!("Worked for {}", format_duration(millis));
    }
    "Worked".to_string()
}

/// The step in progress, for the header of a running group.
fn current_step(items: &[&RowItem], specs: &HashMap<String, RowSpec>) -> String {
    let Some(live) = items.iter().rev().find(|item| item.is_running()).or_else(|| items.last()) else {
        return "Working\u{2026}".to_string();
    };
    if live.kind == Kind::Reasoning {
        return LABEL_THINKING.to_string();
    }
    let Some(spec) = spec_of(specs, &live.id) else { return String::new() };
    if spec.object.is_empty() {
        return spec.label.clone();
    }
    format!("{} {}", spec.label, command_title(&spec.object))
}

//! The transcript as rows: messages stand alone and the work items of one turn between two messages
//! fold into one "Worked for …" group. A thought between two work items belongs to that group; one
//! before the first or after the last keeps its own row.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::extras::{origin_label, row_chips};
use super::footer::turn_footers;
use super::group::finish_group;
use super::item::{RowItem, CODE_HOOK};
use super::kinds::{compaction_phase, is_empty_reasoning, is_invisible, settle_compactions};
use super::labels::{LABEL_LOADING_DETAIL, LABEL_LOAD_FAILED, VERB_SUBAGENT};
use super::message::{message_annotations, message_texts, MessageText, MESSAGE_TEXT_BUDGET};
use super::phase::subagent_phase;
use super::report::refer_to_reports;
use super::resume::apply_resumed_runs;
use super::spec::{inspect_row, RowSpec};
use super::turn::{mark_preamble, mark_turn};
use crate::item::Kind;
use crate::text::opaque_debug;
use crate::time::Zone;

pub(crate) const ROW_USER: &str = "user";
pub(crate) const ROW_ASSISTANT: &str = "assistant";
pub(crate) const ROW_REASONING: &str = "reasoning";
pub(crate) const ROW_WORK: &str = "work";
pub(crate) const ROW_OTHER: &str = "other";
pub(crate) const ROW_PROMPT: &str = "prompt";
pub(crate) const ROW_MODEL: &str = "model";
pub(crate) const ROW_REPORT: &str = "report";
pub(crate) const ROW_LIVE: &str = "live";
pub(crate) const ROW_EMPTY: &str = "empty";

/// One top-level row. A row of a single item names it in `item_id`; a work row carries its group.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
pub struct Row {
    /// Stable while the row exists: the item id, or `work:<first item id>` for a group.
    pub key: String,
    /// `user`, `assistant`, `reasoning`, `work`, `other`, or a row of a subagent transcript.
    #[cfg_attr(test, serde(rename = "type"))]
    pub row_type: &'static str,
    /// The item of a single row.
    pub item_id: String,
    /// The prompt or report of a subagent transcript.
    pub text: String,
    /// The model line of a subagent transcript.
    pub label: String,
    /// Whether the run of an empty subagent transcript is still active.
    pub active: bool,
    /// The quiet line of a completed assistant turn.
    pub footer: String,
    /// The group of a work row.
    pub group: Option<Group>,
    /// Of the newest turn. The Go host has none of this, nor of the two below.
    #[cfg_attr(test, serde(skip))]
    pub current_turn: bool,
    /// Holds only hook runs: nothing the vendor answered.
    #[cfg_attr(test, serde(skip))]
    pub preamble: bool,
    /// The newest turn's message, while only preamble rows stand with it.
    #[cfg_attr(test, serde(skip))]
    pub unanswered: bool,
}

/// One "Worked for …" group.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct Group {
    pub item_ids: Vec<String>,
    /// `Worked for 19s`, or the step in progress while the group runs.
    pub header: String,
    pub running: bool,
    pub failed: i64,
    pub duration_millis: i64,
    pub entries: Vec<GroupEntry>,
    /// Set only in a subagent transcript: a group with a failed call and no running one.
    pub open_by_default: bool,
    pub failed_label: String,
}

/// One line of a group: a single item (with the nested items of a subagent) or a fold.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct GroupEntry {
    pub key: String,
    /// A fold: `verb` and `label` describe it and `item_ids` lists its items.
    pub summary: bool,
    pub item_id: String,
    pub children: Vec<String>,
    pub verb: &'static str,
    pub label: String,
    pub item_ids: Vec<String>,
    /// The collapsible line of the items nested under a subagent.
    pub nested_label: String,
    pub nested_open_by_default: bool,
}

/// An item at a revision and its place in the session.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct ItemRef {
    pub id: String,
    pub sequence: u64,
    pub revision: u64,
}

/// The rows of a window of items and the presentation of every item in it.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
pub struct Projection {
    /// The rows.
    pub rows: Vec<Row>,
    /// Every item of the window, hidden ones included, oldest first.
    pub order: Vec<ItemRef>,
    /// The presentation of each item, by id.
    pub specs: HashMap<String, RowSpec>,
    /// The text of every visible message and thought, by item id.
    pub messages: HashMap<String, MessageText>,
}

opaque_debug!(Row, Group, GroupEntry, ItemRef, Projection);

/// The facts about the session the projection needs.
#[derive(Clone, Default)]
pub struct ProjectOptions {
    /// The session's vendor, for the exit notice.
    pub vendor: String,
    /// The commands of the vendor that start several model runs.
    pub multi_agent_commands: Vec<String>,
    /// The session works: its newest turn has no footer yet.
    pub running: bool,
    /// Leave the completed-turn footers out, as a subagent transcript does.
    pub no_footers: bool,
    /// The ids and task ids of subagent items outside the window, to the item's id: a child of one
    /// is not a row of its own.
    pub known_parents: HashMap<String, String>,
    /// The window reaches the newest item: its rows say which are of the newest turn (FUG-711).
    pub tail: bool,
    /// The window starts inside a turn: that turn has no footer, and its first group is keyed by the
    /// item that truly starts it.
    pub partial_turn: bool,
    /// The subagent items outside the window that a `SendMessage` row of it brought back, by id.
    pub resumed: HashMap<String, RowItem>,
    /// With `partial_turn`, the items of the cut turn before the window; metadata is enough.
    pub older: Vec<RowItem>,
    /// The last turn goes on in newer items: it has no footer on this page.
    pub open_tail_turn: bool,
    /// The bytes of message text one projection may carry; 0 or less is the default.
    pub text_budget: i32,
    /// The zone of the clock labels; `None` is UTC.
    pub zone: Option<Arc<dyn Zone>>,
}

opaque_debug!(ProjectOptions);

fn inspect(item: &RowItem, options: &ProjectOptions) -> RowSpec {
    let mut spec = inspect_row(item);
    spec.fill_detail(item, &options.vendor);
    if spec.opens {
        (spec.detail_loading, spec.detail_failed) = (LABEL_LOADING_DETAIL, LABEL_LOAD_FAILED);
    }
    spec.origin_label = origin_label(item);
    spec.chips = row_chips(item, options);
    if item.kind == Kind::UserMessage {
        spec.attachments.clone_from(&item.view.attachments);
    }
    spec.hidden = is_empty_reasoning(item) || is_invisible(item);
    spec.annotations = message_annotations(item);
    spec
}

/// Builds the rows of `items`, oldest first. The window should start at the start of a turn, so that
/// a group, a fold and a footer are never cut.
pub fn project(items: &[RowItem], options: &ProjectOptions) -> Projection {
    let mut specs: HashMap<String, RowSpec> = items.iter().map(|item| (item.id.clone(), inspect(item, options))).collect();
    apply_resumed_runs(items, &mut specs, &options.resumed);
    settle_compactions(items, &mut specs, options);
    let budget = usize::try_from(options.text_budget).ok().filter(|&budget| budget > 0).unwrap_or(MESSAGE_TEXT_BUDGET);
    let messages = message_texts(items, &specs, budget, options.zone.as_deref());
    let head_id = if options.partial_turn && !options.older.is_empty() {
        cut_head(&options.older, items, &specs, &options.known_parents)
    } else {
        String::new()
    };
    let footers = if options.no_footers { HashMap::new() } else { turn_footers(items, options.running, &cut_turns(items, options)) };
    let window: Vec<&RowItem> = items.iter().collect();
    let mut builder = RowBuilder::new(window, &specs, &options.known_parents);
    builder.head_id = head_id;
    builder.walk(&footers);
    let mut rows = builder.rows;
    let by_id: HashMap<&str, &RowItem> = items.iter().map(|item| (item.id.as_str(), item)).collect();
    for group in rows.iter_mut().filter_map(|row| row.group.as_mut()) {
        finish_group(group, &by_id, &mut specs);
    }
    refer_to_reports(items, &mut specs);
    mark_preamble(&mut rows, &by_id);
    if options.tail {
        mark_turn(&mut rows, items, &options.older, &by_id);
    }
    let order = items.iter().map(|item| ItemRef { id: item.id.clone(), sequence: item.sequence, revision: item.revision }).collect();
    Projection { rows, order, specs, messages }
}

/// The turns a footer would misstate: the first when the window starts inside it, the last when it
/// goes on past the window's end.
fn cut_turns<'a>(items: &'a [RowItem], options: &ProjectOptions) -> HashSet<&'a str> {
    let first = items.first().filter(|_| options.partial_turn);
    let last = items.last().filter(|_| options.open_tail_turn);
    first.into_iter().chain(last).map(|item| item.turn_id.as_str()).collect()
}

/// The id of the item that truly starts the work group a window cut in two; empty when the window's
/// first drawn row is no group or the group starts inside the window. It runs the builder's own
/// rules over the older items and the window together.
fn cut_head(older: &[RowItem], window: &[RowItem], specs: &HashMap<String, RowSpec>, known: &HashMap<String, String>) -> String {
    let mut all: HashMap<String, RowSpec> = older
        .iter()
        .map(|item| {
            let mut spec = inspect_row(item);
            // No view is read for these: a thought may be empty, so it never decides a group.
            spec.hidden = item.kind == Kind::Reasoning || is_invisible(item);
            (item.id.clone(), spec)
        })
        .collect();
    let mut in_window = HashSet::new();
    for item in window {
        all.insert(item.id.clone(), specs.get(&item.id).cloned().unwrap_or_default());
        in_window.insert(item.id.as_str());
    }
    let mut builder = RowBuilder::new(older.iter().chain(window).collect(), &all, known);
    builder.walk(&HashMap::new());
    for row in &builder.rows {
        let Some(group) = &row.group else {
            if in_window.contains(row.item_id.as_str()) {
                break;
            }
            continue;
        };
        if group.item_ids.iter().any(|id| in_window.contains(id.as_str())) {
            let head = group.item_ids.first().filter(|id| !in_window.contains(id.as_str()));
            return head.cloned().unwrap_or_default();
        }
    }
    String::new()
}

struct RowBuilder<'a> {
    items: Vec<&'a RowItem>,
    specs: &'a HashMap<String, RowSpec>,
    parents: HashMap<String, String>,
    compaction_turns: HashSet<&'a str>,
    rows: Vec<Row>,
    pending: Vec<&'a RowItem>,
    pending_ids: HashSet<&'a str>,
    head_id: String,
}

/// Maps a subagent item's id and its task id to the id of the subagent item.
pub(crate) fn subagent_parents(items: &[&RowItem], specs: &HashMap<String, RowSpec>) -> HashMap<String, String> {
    let mut parents = HashMap::new();
    for item in items {
        if subagent_phase(item).is_none() && specs.get(&item.id).is_none_or(|spec| spec.verb != VERB_SUBAGENT) {
            continue;
        }
        parents.insert(item.id.clone(), item.id.clone());
        if !item.meta.task_id.is_empty() {
            parents.entry(item.meta.task_id.clone()).or_insert_with(|| item.id.clone());
        }
    }
    parents
}

/// The subagent item `item` is nested under; `None` for an item of its own.
pub(crate) fn parent_of<'p>(item: &RowItem, parents: &'p HashMap<String, String>) -> Option<&'p str> {
    if item.meta.task_id.is_empty() {
        return None;
    }
    parents.get(&item.meta.task_id).map(String::as_str).filter(|parent| *parent != item.id && !parent.is_empty())
}

fn is_work_kind(kind: Kind) -> bool {
    matches!(kind, Kind::ToolCall | Kind::FileChange | Kind::Subagent | Kind::Command)
}

pub(super) fn is_hook_notice(item: &RowItem) -> bool {
    item.kind == Kind::Notice && item.meta.code == CODE_HOOK
}

fn single(row_type: &'static str, item: &RowItem) -> Row {
    Row { key: item.id.clone(), row_type, item_id: item.id.clone(), ..Row::default() }
}

impl<'a> RowBuilder<'a> {
    fn new(items: Vec<&'a RowItem>, specs: &'a HashMap<String, RowSpec>, known: &HashMap<String, String>) -> Self {
        let compaction_turns = items.iter().filter(|item| !compaction_phase(item).is_empty()).map(|item| item.turn_id.as_str()).collect();
        let mut parents = known.clone();
        parents.extend(subagent_parents(&items, specs));
        Self {
            items,
            specs,
            parents,
            compaction_turns,
            rows: Vec::new(),
            pending: Vec::new(),
            pending_ids: HashSet::new(),
            head_id: String::new(),
        }
    }

    fn push(&mut self, item: &'a RowItem) {
        self.pending.push(item);
        self.pending_ids.insert(&item.id);
    }

    /// Closes the pending run into rows.
    fn flush(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        self.pending_ids.clear();
        let Some(&start) = pending.first() else { return };
        // A compaction turn's hook runs are not work: without a tool or approval beside them they
        // stand as quiet rows next to the compaction instead of a group.
        if self.compaction_turns.contains(start.turn_id.as_str()) && pending.iter().all(|item| is_hook_notice(item)) {
            self.rows.extend(pending.iter().map(|hook| single(ROW_OTHER, hook)));
            return;
        }
        // A thought that ends the run has no work after it: it stands as its own row.
        let end = pending.iter().rposition(|item| item.kind != Kind::Reasoning).map_or(0, |last| last + 1);
        let (work, thoughts) = pending.split_at(end);
        if let Some(head) = work.first() {
            // The first group of a window cut inside a turn is keyed by the item that truly starts it.
            let cut =
                !self.head_id.is_empty() && self.rows.is_empty() && self.items.first().is_some_and(|item| item.turn_id == start.turn_id);
            let key = format!("work:{}", if cut { &self.head_id } else { &head.id });
            let group = Group { item_ids: work.iter().map(|item| item.id.clone()).collect(), ..Group::default() };
            self.rows.push(Row { key, row_type: ROW_WORK, group: Some(group), ..Row::default() });
        }
        self.rows.extend(thoughts.iter().map(|thought| single(ROW_REASONING, thought)));
    }

    /// An item the lead's rows never draw: it draws nothing, or it belongs to a subagent's own view.
    fn skipped(&self, item: &RowItem) -> bool {
        if self.specs.get(&item.id).is_some_and(|spec| spec.hidden) {
            return true;
        }
        // A subagent's own messages and thoughts belong to the subagents view even when its parent
        // is outside the window.
        if matches!(item.kind, Kind::AssistantMessage | Kind::Reasoning) && !item.meta.task_id.is_empty() {
            return true;
        }
        // Child work items only ride the lead's current group when their parent is in it.
        parent_of(item, &self.parents).is_some_and(|parent| !is_work_kind(item.kind) || !self.pending_ids.contains(parent))
    }

    fn walk(&mut self, footers: &HashMap<String, String>) {
        for index in 0..self.items.len() {
            let Some(&item) = self.items.get(index) else { break };
            if self.skipped(item) {
                continue;
            }
            let same_turn = self.pending.first().is_some_and(|start| start.turn_id == item.turn_id);
            // Only a thought inside a run of work folds in; one that starts a segment stands alone.
            let folded = item.kind == Kind::Reasoning && same_turn;
            if is_work_kind(item.kind) || is_hook_notice(item) || folded {
                if !same_turn {
                    self.flush();
                }
                self.push(item);
                continue;
            }
            self.flush();
            self.standalone(item, footers);
        }
        self.flush();
    }

    fn standalone(&mut self, item: &'a RowItem, footers: &HashMap<String, String>) {
        let row = match item.kind {
            Kind::UserMessage => single(ROW_USER, item),
            Kind::AssistantMessage => Row { footer: footers.get(&item.id).cloned().unwrap_or_default(), ..single(ROW_ASSISTANT, item) },
            Kind::Reasoning => single(ROW_REASONING, item),
            // An approval or question that waits for the user is a work row too.
            Kind::Approval => return self.push(item),
            _ => single(ROW_OTHER, item),
        };
        self.rows.push(row);
    }
}

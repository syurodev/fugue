//! The subagent view: the runs of a session, the step each one is on and the header summary.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use super::wording::more_running_label;
use crate::item::Kind;
use crate::row::{
    first, inspect_row, is_digit, is_empty_reasoning, is_letter, is_running_step, one_line, plural, subagent_phase, subagent_status_line,
    Phase, RowItem, RowSpec, LABEL_THINKING, MAX_HEADLINE, TEXT_RUNNING, VERB_RAN,
};
use crate::text::{first_chars, opaque_debug, upper_char};

const MAX_AVATARS: i64 = 3;
const MAX_COUNT: i64 = 99;
const TINT_COUNT: u32 = 4;

/// What the Now bar of an active run says.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
pub struct NowBar {
    /// `step` while a step is in progress and `idle` when none is.
    pub mode: &'static str,
    /// The step waits for the user.
    pub warning: bool,
    /// The step's verb.
    pub label: String,
    /// The step's object on one line.
    pub object: String,
    /// The other steps in progress besides the one shown.
    pub more: i64,
    /// `+N running` for `more`; empty when none.
    pub more_label: String,
    /// The verb and the whole command, then `+N running`.
    pub tooltip: String,
}

/// The avatar of one run on the header button.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
pub struct SubagentAvatar {
    /// One letter or digit of the title; empty when there is none.
    pub initial: String,
    /// Indexes the four non-status tones; stable for as long as the run id lives.
    pub tint: u32,
    /// `active`, `danger` or `none`.
    pub status: &'static str,
}

/// One subagent item with its nested items.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, PartialEq)]
#[allow(missing_docs)]
pub struct SubagentRun {
    pub id: String,
    pub task_id: String,
    pub title: String,
    pub prompt: String,
    pub output: String,
    #[cfg_attr(test, serde(serialize_with = "crate::tests::phase"))]
    pub phase: Phase,
    pub status_line: String,
    /// The host's name of the phase for the status badge.
    pub phase_label: &'static str,
    /// The display name of the model the run's own frames named; empty while none did.
    pub model: String,
    /// The vendor's name with the model, set by the host.
    pub agent_label: String,
    pub danger: bool,
    pub background: bool,
    pub step_count: i64,
    pub duration_millis: i64,
    pub active_tool: String,
    /// The steps in progress right now, oldest first; empty for a run that is not active.
    pub running_steps: Vec<String>,
    pub child_ids: Vec<String>,
    pub now: Option<NowBar>,
    pub avatar: SubagentAvatar,
}

/// The runs of a session and the summary the header button shows.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default)]
pub struct SubagentsView<'a> {
    /// Active runs first, then newest first.
    pub runs: Vec<SubagentRun>,
    /// Every run the view or the client knows of.
    pub total: i64,
    /// The runs still working.
    pub active_count: i64,
    /// The runs that failed.
    pub failed: i64,
    /// The newest active run's title.
    pub headline: String,
    /// The button's tooltip.
    pub tooltip: String,
    /// The button's spoken label.
    pub aria_label: String,
    /// The runs past the avatars shown.
    pub overflow: i64,
    /// `+N` for `overflow`.
    pub overflow_label: String,
    /// The presentation of every item given.
    pub specs: HashMap<String, RowSpec>,
    #[cfg_attr(test, serde(skip))]
    pub(super) children_by_run: HashMap<&'a str, Vec<&'a RowItem>>,
}

opaque_debug!(NowBar, SubagentAvatar, SubagentRun, SubagentsView<'_>);

/// A step's verb and object on one line.
fn step_text(spec: &RowSpec) -> String {
    let object = one_line(&spec.object);
    if object.is_empty() {
        return spec.label.clone();
    }
    format!("{} {object}", spec.label)
}

/// The step a run is on: the last one that waits for the user, else the last one running.
fn newest_step<'s>(steps: &[&RowItem], specs: &'s HashMap<String, RowSpec>) -> Option<&'s RowSpec> {
    let mut newest: Option<&RowSpec> = None;
    for spec in steps.iter().filter_map(|step| specs.get(&step.id)) {
        if newest.is_none_or(|newest| spec.warning || !newest.warning) {
            newest = Some(spec);
        }
    }
    newest
}

fn now_bar(phase: Phase, steps: &[&RowItem], specs: &HashMap<String, RowSpec>) -> Option<NowBar> {
    if !phase.is_active() {
        return None;
    }
    let Some(spec) = newest_step(steps, specs) else {
        let label = if phase == Phase::Background { "Waiting for the next step" } else { LABEL_THINKING };
        return Some(NowBar { mode: "idle", label: label.to_string(), tooltip: label.to_string(), ..NowBar::default() });
    };
    let object = one_line(&spec.object);
    let whole = if spec.verb == VERB_RAN && !spec.command.is_empty() { spec.command.trim() } else { &object };
    let mut tooltip = spec.label.clone();
    if !whole.is_empty() {
        tooltip.push(' ');
        tooltip.push_str(whole);
    }
    let more = i64::try_from(steps.len()).unwrap_or(i64::MAX) - 1;
    let more_label = more_running_label(more);
    if more > 0 {
        tooltip.push('\n');
        tooltip.push_str(&more_label);
    }
    Some(NowBar { mode: "step", warning: spec.warning, label: spec.label.clone(), object, more, more_label, tooltip })
}

static MODEL_NAME: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^claude-([a-z]+)((?:-[0-9]{1,2})+)(?:-[0-9]{8})?$").ok());

/// `claude-sonnet-4-6` as `Sonnet 4.6`; any other name is kept as given.
fn model_display_name(model: &str) -> String {
    let name = model.trim();
    let parts = MODEL_NAME.as_ref().and_then(|pattern| pattern.captures(name));
    let Some((family, version)) = parts.and_then(|found| Some((found.get(1)?.as_str(), found.get(2)?.as_str()))) else {
        return name.to_string();
    };
    let mut letters = family.chars();
    let initial = letters.next().map(|c| c.to_ascii_uppercase()).into_iter();
    let family: String = initial.chain(letters).collect();
    format!("{family} {}", version.trim_start_matches('-').replace('-', "."))
}

/// `id` when it names a model, else empty: a vendor marks a message it wrote itself with a
/// placeholder such as `<synthetic>`.
pub fn known_model(id: &str) -> &str {
    let id = id.trim();
    if id.starts_with('<') {
        ""
    } else {
        id
    }
}

/// The model for the transcript of a run that records none: its first message that names one, else
/// any child.
pub(super) fn child_model(children: &[&RowItem]) -> String {
    let named = |child: &&&RowItem| !known_model(&child.meta.model).is_empty();
    let message = children.iter().filter(|child| child.kind == Kind::AssistantMessage).find(named);
    message.or_else(|| children.iter().find(named)).map_or_else(String::new, |child| model_display_name(&child.meta.model))
}

/// The hash that keeps a run's tint for as long as its id lives.
fn fnv1a(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

/// The first letter or digit of the title, upper-cased.
fn initial_of(title: &str) -> String {
    title.chars().find(|&c| is_letter(c) || is_digit(c)).map(|c| upper_char(c).to_string()).unwrap_or_default()
}

fn avatar_of(id: &str, title: &str, phase: Phase, danger: bool) -> SubagentAvatar {
    let status = if phase.is_active() {
        "active"
    } else if danger {
        "danger"
    } else {
        "none"
    };
    SubagentAvatar { initial: initial_of(title), tint: fnv1a(id) % TINT_COUNT, status }
}

/// A headline within its most characters.
fn clip(text: &str) -> String {
    if text.chars().count() <= MAX_HEADLINE {
        return text.to_string();
    }
    format!("{}\u{2026}", first_chars(text, MAX_HEADLINE - 1).trim_end_matches([' ', '\t', '\n']))
}

/// Reads the subagent runs of `items` (oldest first), attaching the nested items matched by task id
/// or parent id. `background_fallback` is how many background runs the client knows of from another
/// source: the view counts at least that many, and counts them as active.
pub fn extract_subagents(items: &[RowItem], background_fallback: i64) -> SubagentsView<'_> {
    let mut view = SubagentsView::default();
    let mut parent_by_key: HashMap<&str, &str> = HashMap::new();
    let mut parents = Vec::new();
    for item in items {
        view.specs.insert(item.id.clone(), inspect_row(item));
        let Some(phase) = subagent_phase(item) else { continue };
        parents.push((item, phase));
        parent_by_key.insert(&item.id, &item.id);
        if !item.meta.task_id.is_empty() {
            parent_by_key.entry(&item.meta.task_id).or_insert(&item.id);
        }
    }
    for item in items {
        if item.meta.task_id.is_empty() || is_empty_reasoning(item) {
            continue;
        }
        let parent = parent_by_key.get(item.meta.task_id.as_str()).filter(|&&parent| !parent.is_empty() && parent != item.id);
        if let Some(&parent) = parent {
            view.children_by_run.entry(parent).or_default().push(item);
        }
    }
    view.runs = parents.iter().rev().map(|&(item, phase)| view.run(item, phase)).collect();
    view.runs.sort_by_key(|run| !run.phase.is_active());
    view.summarize(background_fallback);
    view
}

impl SubagentsView<'_> {
    fn run(&self, item: &RowItem, phase: Phase) -> SubagentRun {
        let query = self.specs.get(&item.id).map_or("", |spec| spec.query.as_str());
        let children = self.children_by_run.get(item.id.as_str()).map_or(&[][..], Vec::as_slice);
        let steps: Vec<&RowItem> = children.iter().copied().filter(|child| phase.is_active() && is_running_step(child)).collect();
        let work = children.iter().filter(|child| !matches!(child.kind, Kind::AssistantMessage | Kind::Reasoning)).count();
        let step_count = i64::try_from(work).unwrap_or(i64::MAX).max(item.meta.step_count);
        let line = subagent_status_line(item);
        let danger = line.as_ref().is_some_and(|(_, danger)| *danger);
        let status_line = match (newest_step(&steps, &self.specs), line) {
            (Some(step), _) => step_text(step),
            (None, Some((line, _))) => line,
            (None, None) if step_count <= 0 => TEXT_RUNNING.to_string(),
            (None, None) => format!("Running \u{b7} {}", plural(step_count, "step", "steps")),
        };
        let title = first(&[query, &item.view.title, &item.meta.tool, "Subagent"]);
        SubagentRun {
            avatar: avatar_of(&item.id, &title, phase, danger),
            id: item.id.clone(),
            task_id: item.meta.task_id.clone(),
            title,
            // An item stored before the prompt was kept shows its description, as Go does.
            prompt: if item.view.prompt.is_empty() { item.view.input.clone() } else { item.view.prompt.clone() },
            output: item.view.text.clone(),
            phase,
            status_line,
            phase_label: phase.label(),
            model: model_display_name(known_model(&item.meta.model)),
            agent_label: String::new(),
            danger,
            background: item.meta.background,
            step_count,
            duration_millis: item.meta.duration_millis,
            active_tool: item.meta.tool.clone(),
            running_steps: steps.iter().map(|step| step.id.clone()).collect(),
            child_ids: children.iter().map(|child| child.id.clone()).collect(),
            now: now_bar(phase, &steps, &self.specs),
        }
    }

    /// Fills the header summary.
    fn summarize(&mut self, background_fallback: i64) {
        let count = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
        let active = count(self.runs.iter().filter(|run| run.phase.is_active()).count());
        self.failed = count(self.runs.iter().filter(|run| run.avatar.status == "danger").count());
        self.total = count(self.runs.len()).max(background_fallback);
        self.active_count = active.max(background_fallback);
        if self.total == 0 {
            return;
        }
        let (total, active, failed) = (self.total, self.active_count, self.failed);
        self.headline = self.runs.first().map_or_else(|| format!("{active} running"), |run| run.title.clone());
        self.overflow = total.saturating_sub(total.min(MAX_AVATARS));
        self.overflow_label = if self.overflow > MAX_COUNT { format!("{MAX_COUNT}+") } else { format!("+{}", self.overflow) };
        let mut counts = format!("{total} total");
        if active > 0 {
            counts = format!("{active} running, {counts}");
        }
        let mut tail = String::new();
        if failed > 0 {
            tail = format!(", {failed} failed");
            counts.push_str(&tail);
        }
        self.tooltip =
            if !self.runs.is_empty() && !self.headline.is_empty() { format!("{} \u{b7} {counts}", clip(&self.headline)) } else { counts };
        let noun = |count: i64| if count == 1 { "subagent" } else { "subagents" };
        self.aria_label = if active > 0 {
            format!("{active} running {}, {total} total{tail}. Open subagents", noun(active))
        } else {
            format!("{total} {}{tail}. Open subagents", noun(total))
        };
    }
}

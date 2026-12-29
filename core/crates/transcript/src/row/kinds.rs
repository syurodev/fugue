//! The quiet rows: each kind that is not a tool reads through one small, typed summary the host
//! builds, so a client never parses notice text.

use std::collections::HashMap;
use std::sync::LazyLock;

use fugue_urlpolicy::is_public_https_url;
use regex::Regex;

use super::extras::{
    summarize_notice, summarize_plan, NoticeSummary, PlanSummary, CODE_CHANGE_DONE, CODE_COMPACTED, CODE_COMPACT_FAILED, LEVEL_ERROR,
};
use super::footer::{turn_that_runs, VENDOR_ORIGIN};
use super::item::*;
use super::labels::*;
use super::project::ProjectOptions;
use super::report::{summarize_report, ReportSummary};
use super::spec::RowSpec;
use crate::item::{Kind, NOTICE_AGENT_MESSAGE, NOTICE_AGENT_MESSAGE_LOST, NOTICE_SUBAGENT_REPORT, NOTICE_SUBAGENT_REPORT_LOST};
use crate::text::opaque_debug;
use crate::time::unix_millis;
use crate::view::FileSummary;

/// The reasoning state of a thought the vendor hid: it carries no text anywhere.
pub(crate) const REASONING_REDACTED: &str = "redacted";

const CODE_VENDOR_EXIT: &str = "vendor_exit";

/// One vendor hook run.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct HookSummary {
    pub name: String,
    pub event: String,
    pub outcome: &'static str,
    /// Empty when the hook reported none.
    pub exit_code: String,
    /// The glyph after the name and its spoken form.
    pub mark: &'static str,
    pub mark_label: &'static str,
    /// What a failed hook adds after its name.
    pub failure: String,
    /// What the opened row says before the output.
    pub detail: String,
    pub output: String,
    pub title: String,
}

/// A context compaction. The body is the CLI's own summary of the earlier conversation: untrusted
/// vendor text, drawn as plain text.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct CompactedSummary {
    pub phase: &'static str,
    pub title: String,
    pub body: String,
    pub label: String,
    /// When it began and its last update; zero when unknown.
    pub started_unix_millis: i64,
    pub updated_unix_millis: i64,
}

/// A vendor process that ended by itself.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct VendorExitSummary {
    pub title: String,
    pub tail: String,
    /// The vault was locked: the code and the tail are hidden.
    pub locked: bool,
    pub locked_label: &'static str,
}

/// A published code change. The link is the vendor's address, untrusted: the client opens it only
/// after its own check.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct CodeChangeSummary {
    pub text: String,
    pub link: String,
    pub open_label: &'static str,
}

/// A turn's file diff: counts and paths, no diff text.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct TurnDiffSummary {
    pub label: String,
    pub changed_files: i64,
    pub files: Vec<FileSummary>,
    pub partial: bool,
    pub overlapped: bool,
    pub partial_label: &'static str,
    pub overlapped_label: &'static str,
    pub files_note: &'static str,
}

/// The quiet line of a thought.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct ReasoningSummary {
    pub label: String,
    pub opens: bool,
    pub redacted: bool,
    /// A thought in progress is open, a finished one is closed.
    pub open_by_default: bool,
}

/// The typed summary of a quiet row; at most one field is set.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct RowDetail {
    pub hook: Option<HookSummary>,
    pub compacted: Option<CompactedSummary>,
    pub vendor_exit: Option<VendorExitSummary>,
    pub code_change: Option<CodeChangeSummary>,
    pub turn_diff: Option<TurnDiffSummary>,
    pub reasoning: Option<ReasoningSummary>,
    pub plan: Option<PlanSummary>,
    pub notice: Option<NoticeSummary>,
    /// Left out of the Go vectors while unset, which know no such row.
    #[cfg_attr(test, serde(skip_serializing_if = "Option::is_none"))]
    pub report: Option<ReportSummary>,
}

opaque_debug!(HookSummary, CompactedSummary, VendorExitSummary, CodeChangeSummary, TurnDiffSummary, ReasoningSummary, RowDetail);

/// Reads a hook notice. The host's level is the verdict on failure; a hook that never answered is
/// unknown, not a success.
pub fn summarize_hook(item: &RowItem) -> HookSummary {
    let hook = item.view.hook.as_ref();
    let event = hook.map_or("", |h| h.event.as_str());
    let outcome_text = hook.map_or("", |h| h.outcome.as_str());
    let name = hook.map_or("", |h| h.name.trim());
    let exit_code = hook.filter(|h| h.answered).map(|h| h.exit_code.to_string()).unwrap_or_default();
    let (outcome, mark, mark_label) = if item.meta.level == LEVEL_ERROR {
        ("failed", "\u{2717}", STATUS_FAILED)
    } else if hook.is_some_and(|h| !h.answered) {
        ("unknown", "?", "no result")
    } else {
        ("ok", "\u{2713}", STATUS_SUCCEEDED)
    };
    let failure = match outcome {
        "failed" if !exit_code.is_empty() && exit_code != "0" => format!("exit {exit_code}"),
        "failed" => first(&[outcome_text, STATUS_FAILED]),
        _ => String::new(),
    };
    let exit = if exit_code.is_empty() { String::new() } else { format!("exit {exit_code}") };
    let detail = join_non_empty(&[event, outcome_text, &exit], " \u{b7} ");
    // `SessionStart:startup` reads as `SessionStart · startup`.
    let spaced = first(&[name, event, CODE_HOOK]).split(':').map(str::trim).collect::<Vec<_>>().join(" \u{b7} ");
    HookSummary {
        name: spaced.clone(),
        event: event.to_string(),
        outcome,
        exit_code,
        mark,
        mark_label,
        failure,
        detail,
        output: item.view.text.clone(),
        title: spaced,
    }
}

const PHASE_COMPACTING: &str = "running";
const PHASE_COMPACTED: &str = "done";
const PHASE_COMPACT_FAILED: &str = "failed";

/// Empty for an item that is not a compaction notice.
pub(crate) fn compaction_phase(item: &RowItem) -> &'static str {
    if item.kind != Kind::Notice {
        return "";
    }
    match item.meta.code.as_str() {
        CODE_COMPACTED => PHASE_COMPACTED,
        CODE_COMPACT_FAILED => PHASE_COMPACT_FAILED,
        "status" if item.view.text.trim() == "compacting" => PHASE_COMPACTING,
        _ => "",
    }
}

/// A `compacting` row that nothing closed, as earlier versions stored every compaction: hidden beside the row its
/// turn compacted to, else drawn as not finished once its turn is over.
pub(crate) fn settle_compactions(items: &[RowItem], specs: &mut HashMap<String, RowSpec>, options: &ProjectOptions) {
    let newest = turn_that_runs(items);
    let goes_on = items.last().filter(|_| options.open_tail_turn).map(|item| item.turn_id.as_str());
    for (at, item) in items.iter().enumerate() {
        if compaction_phase(item) != PHASE_COMPACTING {
            continue;
        }
        let Some(spec) = specs.get_mut(&item.id) else { continue };
        let turn = item.turn_id.as_str();
        if items.iter().skip(at + 1).any(|later| later.turn_id == turn && compaction_phase(later) == PHASE_COMPACTED) {
            spec.hidden = true;
            continue;
        }
        // A turn of the vendor's own runs in a session that does not: only its usage or a later turn ends it.
        let over = goes_on != Some(turn)
            && (newest != Some(turn)
                || items.iter().any(|other| other.turn_id == turn && other.kind == Kind::Usage)
                || (!options.running && item.turn_origin != VENDOR_ORIGIN));
        if let Some(summary) = spec.detail.compacted.as_mut().filter(|_| over) {
            summary.phase = PHASE_COMPACT_FAILED;
            summary.label = LABEL_COMPACT_FAILED.to_string();
            summary.title = LABEL_COMPACT_FAILED.to_string();
        }
    }
}

/// A token count written as digits; `None` for anything else or one too large.
pub(crate) fn parse_count(digits: &str) -> Option<i64> {
    digits.bytes().all(|b| b.is_ascii_digit()).then(|| digits.parse().ok()).flatten()
}

/// Rewords `(123456 tokens before)` with a short count.
fn tokens_before(headline: &str) -> String {
    const TAIL: &str = " tokens before)";
    let open = headline.rfind('(');
    let from = open.unwrap_or(0);
    let found = open.zip(headline.get(from..).and_then(|rest| rest.find(TAIL)).map(|at| from + at));
    let Some((open, end)) = found else { return headline.to_string() };
    let Some(count) = headline.get(open + 1..end).and_then(parse_count) else { return headline.to_string() };
    let (before, after) = (headline.get(..open).unwrap_or(""), headline.get(end + TAIL.len()..).unwrap_or(""));
    format!("{before}({}{TAIL}{after}", format_token_count(count))
}

fn summarize_compacted(item: &RowItem, phase: &'static str) -> CompactedSummary {
    let (head, body) = item.view.text.split_once("\n\n").unwrap_or((&item.view.text, ""));
    let title = tokens_before(&first(&[head, "Context compacted"]));
    let label = match phase {
        PHASE_COMPACTING => LABEL_COMPACTING.to_string(),
        PHASE_COMPACT_FAILED => first(&[head, LABEL_COMPACT_FAILED]),
        _ => title.clone(),
    };
    let started = item.created_at.map_or(0, unix_millis);
    let updated = item.updated_at.map_or(0, |at| unix_millis(at).max(started));
    CompactedSummary { phase, title, body: body.trim().to_string(), label, started_unix_millis: started, updated_unix_millis: updated }
}

/// The fixed sentence an older row carries without the typed exit code.
static LEGACY_EXIT: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^The vendor process exited by itself with exit code (-?[0-9]+)\.").ok());

fn vendor_name(vendor: &str) -> &'static str {
    match vendor {
        "claude" => "Claude",
        "codex" => "Codex",
        "agy" => "Antigravity",
        _ => "The vendor",
    }
}

fn summarize_vendor_exit(item: &RowItem, vendor: &str) -> VendorExitSummary {
    let mut title = format!("{} exited", vendor_name(vendor));
    if item.locked {
        return VendorExitSummary { title, locked: true, locked_label: LABEL_LOCKED, ..VendorExitSummary::default() };
    }
    let (lead, tail) = item.view.text.split_once("\n\n").unwrap_or((&item.view.text, ""));
    let legacy = || LEGACY_EXIT.as_ref()?.captures(lead)?.get(1).map(|code| code.as_str().to_string());
    if let Some(code) = item.view.exit_code.map(|code| code.to_string()).or_else(legacy) {
        title.push_str(&format!(" (code {code})"));
    }
    VendorExitSummary { title, tail: tail.trim().to_string(), ..VendorExitSummary::default() }
}

fn summarize_code_change(item: &RowItem) -> CodeChangeSummary {
    const PUBLISHED: &str = "Code change published";
    if item.locked {
        return CodeChangeSummary { text: PUBLISHED.to_string(), ..CodeChangeSummary::default() };
    }
    let link = if is_public_https_url(&item.view.link) { item.view.link.clone() } else { String::new() };
    let open_label = if link.is_empty() { "" } else { LABEL_OPEN };
    CodeChangeSummary { text: first(&[&item.view.text, PUBLISHED]), link, open_label }
}

pub(crate) fn turn_diff_changed_files(meta: &RowMeta) -> i64 {
    [meta.files_modified, meta.files_deleted, meta.files_renamed].iter().fold(meta.files_added, |sum, &n| sum.saturating_add(n))
}

fn summarize_turn_diff(item: &RowItem) -> TurnDiffSummary {
    let count = turn_diff_changed_files(&item.meta);
    let noun = if count == 1 { "file" } else { "files" };
    let partial = item.meta.status == crate::item::TURN_DIFF_PARTIAL;
    let overlapped = item.meta.overlapped;
    TurnDiffSummary {
        label: format!("Turn diff \u{b7} {count} {noun}"),
        changed_files: count,
        files: item.view.files.clone(),
        partial,
        overlapped,
        partial_label: if partial { LABEL_PARTIAL } else { "" },
        overlapped_label: if overlapped { LABEL_OVERLAPPED } else { "" },
        files_note: if partial { NOTE_FILES_SHORT } else { "" },
    }
}

fn summarize_reasoning(item: &RowItem) -> ReasoningSummary {
    let redacted = item.meta.reasoning_state == REASONING_REDACTED;
    let mut label = if item.streaming {
        LABEL_THINKING.to_string()
    } else if item.meta.duration_millis > 0 {
        format!("Thought for {}", format_duration(item.meta.duration_millis))
    } else {
        "Thought".to_string()
    };
    if redacted {
        label.push_str(" (hidden by the vendor)");
    }
    ReasoningSummary { label, opens: !item.view.text.is_empty() && !redacted, redacted, open_by_default: item.streaming && !redacted }
}

/// A finished thought with nothing to show: it draws nothing and breaks nothing.
pub fn is_empty_reasoning(item: &RowItem) -> bool {
    item.kind == Kind::Reasoning
        && !item.streaming
        && item.view.text.is_empty()
        && item.meta.reasoning_state != REASONING_REDACTED
        && item.meta.duration_millis <= 0
}

/// The vendor answered a steered message in a turn of its own. The answer stands under the message,
/// so there is nothing to tell the user.
const CODE_LATE_STEER: &str = "late_steer";

/// An item that draws nothing: token usage, quota windows, the diff of a turn that changed no
/// file and the note of a late steer. Like an empty thought it must not close a group.
pub(crate) fn is_invisible(item: &RowItem) -> bool {
    match item.kind {
        Kind::Notice => item.meta.code == CODE_LATE_STEER,
        Kind::Usage | Kind::Quota => true,
        Kind::TurnDiff => turn_diff_changed_files(&item.meta) == 0,
        _ => false,
    }
}

impl RowSpec {
    /// Fills the typed summary of an item that reads as a quiet row. `vendor` names the session's
    /// vendor process for the exit notice.
    pub fn fill_detail(&mut self, item: &RowItem, vendor: &str) {
        match item.kind {
            Kind::Plan => self.detail.plan = Some(summarize_plan(item)),
            Kind::Reasoning => {
                let summary = summarize_reasoning(item);
                self.opens = summary.opens;
                self.detail.reasoning = Some(summary);
            }
            Kind::TurnDiff => self.detail.turn_diff = Some(summarize_turn_diff(item)),
            Kind::Notice => self.fill_notice_detail(item, vendor),
            _ => {}
        }
    }

    fn fill_notice_detail(&mut self, item: &RowItem, vendor: &str) {
        match item.meta.code.as_str() {
            NOTICE_SUBAGENT_REPORT | NOTICE_AGENT_MESSAGE => {
                // The text is read when the row is opened: a window of them stays small.
                self.opens = !item.locked && !item.view.text.trim().is_empty();
                self.detail.report = Some(summarize_report(item));
            }
            NOTICE_SUBAGENT_REPORT_LOST | NOTICE_AGENT_MESSAGE_LOST => {
                self.opens = false;
                self.detail.report = Some(summarize_report(item));
            }
            CODE_HOOK => {
                let summary = summarize_hook(item);
                self.opens = !summary.output.trim().is_empty();
                self.detail.hook = Some(summary);
            }
            CODE_VENDOR_EXIT => self.detail.vendor_exit = Some(summarize_vendor_exit(item, vendor)),
            CODE_CHANGE_DONE => self.detail.code_change = Some(summarize_code_change(item)),
            _ => match compaction_phase(item) {
                "" => self.detail.notice = Some(summarize_notice(item)),
                phase => self.detail.compacted = Some(summarize_compacted(item, phase)),
            },
        }
    }
}

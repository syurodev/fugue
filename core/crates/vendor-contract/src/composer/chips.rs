//! The effort and permission chips, the context refresh hint and the multi-agent warning.

use crate::composer::{effort_levels, EffortLevel};
use crate::controls::{EffortSwitch, ModeInfo, ModeSwitch};

/// The tooltip of an auto-approving mode.
pub const AUTO_APPROVES_TOOLTIP: &str = "Auto-approves actions; the vendor decides what still asks.";
/// The tooltip of a mode that cannot change.
pub const READ_ONLY_MODE_TOOLTIP: &str = "Fixed for this session \u{2014} this vendor cannot change mode mid-session";

/// An event that makes the context usage stale; it is read on these only, never on a timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum ContextRefreshEvent {
    TurnEnd,
    Compaction,
    ModelChange,
}

impl ContextRefreshEvent {
    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TurnEnd => "turn_end",
            Self::Compaction => "compaction",
            Self::ModelChange => "model_change",
        }
    }
}

/// The states in which a turn is still going.
pub const CONTEXT_TURN_STATES: [&str; 2] = ["running", "awaiting_approval"];
/// The events of the policy every session follows.
pub const CONTEXT_REFRESH_EVENTS: [ContextRefreshEvent; 3] =
    [ContextRefreshEvent::TurnEnd, ContextRefreshEvent::Compaction, ContextRefreshEvent::ModelChange];

/// The agy commands that start several model runs inside one session.
pub fn multi_agent_commands(vendor: &str) -> &'static [&'static str] {
    if vendor == crate::AGY {
        &["swarm", "teamwork", "run-workflow"]
    } else {
        &[]
    }
}

/// What the effort chip shows.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct EffortChip {
    pub label: String,
    pub pending: bool,
    pub read_only: bool,
    pub tooltip: &'static str,
}

/// The chip of the level in effect; a stopped session takes no change.
pub fn effort_chip(effort: &str, mode: Option<EffortSwitch>, turn_active: bool, stopped: bool) -> EffortChip {
    let label = effort_levels().iter().find(|l| l.id == effort).map_or(effort, |l| l.label);
    let (read_only, tooltip) = if stopped {
        (true, "Resume the session to change effort")
    } else if mode.is_none() {
        (true, "Fixed for this session \u{2014} this vendor cannot change effort mid-session")
    } else if turn_active {
        (false, "Applies from the next turn")
    } else {
        (false, "Reasoning effort")
    };
    EffortChip { label: label.to_owned(), pending: false, read_only, tooltip }
}

/// The offered levels, Auto first when the session can go back to it.
pub fn effort_menu(offered: &[String], auto: bool) -> Vec<EffortLevel> {
    if offered.is_empty() {
        return Vec::new();
    }
    effort_levels().into_iter().filter(|l| (l.id.is_empty() && auto) || offered.iter().any(|o| o == l.id)).collect()
}

/// The vendor's modes, cut to those the session offers when it lists them.
pub fn permission_options(all: &[ModeInfo], available: &[String]) -> Vec<ModeInfo> {
    all.iter().filter(|o| available.is_empty() || available.contains(&o.id)).cloned().collect()
}

/// What the permission chip shows.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct PermissionChip {
    pub label: String,
    pub auto_approves: bool,
    pub pending: bool,
    pub read_only: bool,
    pub tooltip: &'static str,
}

/// `effective` is the mode in effect or the draft's choice; `pending` one not yet confirmed.
pub fn permission_chip(all: &[ModeInfo], mode: Option<ModeSwitch>, effective: &str, pending: &str, started: bool) -> PermissionChip {
    let shown = if pending.is_empty() { effective } else { pending };
    let option = all.iter().find(|o| o.id == shown);
    let mut label = if shown.is_empty() { "Vendor default".to_owned() } else { option.map_or(shown, |o| &o.label).to_owned() };
    let auto_approves = !shown.is_empty() && option.is_some_and(|o| o.auto_approves);
    let read_only = started && mode.is_none();
    if !pending.is_empty() {
        label.push('\u{2026}');
    }
    let tooltip = if read_only {
        READ_ONLY_MODE_TOOLTIP
    } else if auto_approves {
        AUTO_APPROVES_TOOLTIP
    } else {
        "Permission mode"
    };
    PermissionChip { label, auto_approves, pending: !pending.is_empty(), read_only, tooltip }
}

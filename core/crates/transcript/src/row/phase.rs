//! Where a subagent run stands, and the right-hand text of its row.

use super::item::*;
use super::labels::*;
use crate::item::Kind;

/// Where a subagent run stands. A background run stays in the background until the vendor reports
/// its end.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub enum Phase {
    Running,
    Background,
    Finished,
    Failed,
    Stopped,
    Ended,
}

impl Phase {
    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Background => "background",
            Self::Finished => "finished",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
            Self::Ended => "ended",
        }
    }

    /// Whether the run is still working.
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Background)
    }

    /// The host's name of the phase, for its status badge.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Running => TEXT_RUNNING,
            Self::Background => TEXT_IN_BACKGROUND,
            Self::Finished => "Finished",
            Self::Failed => "Failed",
            Self::Stopped => "Stopped",
            Self::Ended => "Ended",
        }
    }
}

/// The phase of a subagent item; `None` for any other item.
pub fn subagent_phase(item: &RowItem) -> Option<Phase> {
    if item.kind != Kind::Subagent {
        return None;
    }
    Some(match item.meta.status.as_str() {
        STATUS_SUCCEEDED => Phase::Finished,
        STATUS_FAILED => Phase::Failed,
        "cancelled" => Phase::Stopped,
        STATUS_PENDING | STATUS_RUNNING if item.meta.background => Phase::Background,
        STATUS_PENDING | STATUS_RUNNING => Phase::Running,
        _ => Phase::Ended,
    })
}

/// `1 step`, `12 steps`.
pub(crate) fn plural(count: i64, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The right-hand text of a subagent row, such as `In background · 12 steps · 3m 2s · Bash`, and
/// whether it is a failure. `None` for a foreground run that has not ended.
pub(crate) fn subagent_status_line(item: &RowItem) -> Option<(String, bool)> {
    let phase = subagent_phase(item).filter(|&phase| phase != Phase::Running)?;
    let headline = if phase == Phase::Background { TEXT_IN_BACKGROUND } else { phase.label() };
    let steps = if item.meta.step_count > 0 { plural(item.meta.step_count, "step", "steps") } else { String::new() };
    let duration = if item.meta.duration_millis > 0 { format_duration(item.meta.duration_millis) } else { String::new() };
    let tool = if phase == Phase::Background { item.meta.tool.as_str() } else { "" };
    Some((join_non_empty(&[headline, &steps, &duration, tool], " \u{b7} "), phase == Phase::Failed))
}

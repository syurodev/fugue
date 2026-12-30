//! The changed-line marks of a file (FUG-496): what the host says differs from the file as the
//! last turn that changed it found it. The client compares nothing: it bounds and keeps what it is
//! answered.
//!
//! Old text is the user's: no type here prints it.

use std::sync::Arc;

use super::code::MAX_CODE_TEXT_BYTES;
use super::pb::workspace::{LineChange as WireChange, LineMarks as WireMarks};
use super::redacted::redacted_debug;

/// The most changes one answer holds: the host's limit.
pub const MAX_LINE_CHANGES: usize = 4000;

/// What a read with marks asks beside the file.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct MarksAsk {
    /// The session the file was opened from; empty takes the latest turn of the workspace.
    pub session_id: String,
    /// The `old_start_line` of the change whose old text is wanted whole, or 0.
    pub full_old_line: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Changed,
    Deleted,
}

/// One place that differs.
#[derive(Clone, PartialEq, Eq)]
pub struct LineChange {
    pub kind: ChangeKind,
    /// The first line of the change, from 1. A deletion stands before it; one past the last line
    /// at the end.
    pub start_line: u32,
    pub line_count: u32,
    pub old_start_line: u32,
    pub old_line_count: u32,
    /// What stood there, joined by line feeds; `old_text_cut` says it is not all of it.
    pub old_text: Arc<str>,
    pub old_text_cut: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub enum LineMarks {
    Ready {
        turn_id: String,
        changes: Arc<[LineChange]>,
        added: u64,
        removed: u64,
    },
    /// No baseline is kept: not the same as nothing changed.
    NoBaseline,
    TooLarge,
    /// The vault is locked, so no old text is given.
    Locked,
}

fn line(of: i64) -> u32 {
    u32::try_from(of).unwrap_or(0)
}

/// `None` for a change that is no place in a file.
fn change(wire: WireChange) -> Option<LineChange> {
    let kind = match wire.kind.as_str() {
        "added" => ChangeKind::Added,
        "changed" => ChangeKind::Changed,
        "deleted" => ChangeKind::Deleted,
        _ => return None,
    };
    let (start_line, old_start_line) = (line(wire.start_line), line(wire.old_start_line));
    if start_line == 0 || old_start_line == 0 || wire.old_text.len() > MAX_CODE_TEXT_BYTES {
        return None;
    }
    Some(LineChange {
        kind,
        start_line,
        line_count: line(wire.line_count),
        old_start_line,
        old_line_count: line(wire.old_line_count),
        old_text: wire.old_text.into(),
        old_text_cut: wire.old_text_cut,
    })
}

impl LineMarks {
    /// What a status or a change this client does not know says is nothing: no baseline.
    pub(super) fn from_wire(wire: WireMarks) -> Self {
        match wire.status.as_str() {
            "too_large" => Self::TooLarge,
            "locked" => Self::Locked,
            "ready" if wire.changes.len() <= MAX_LINE_CHANGES => {
                let count = wire.changes.len();
                let changes: Vec<LineChange> = wire.changes.into_iter().filter_map(change).collect();
                // In the order of the file, which every look-up counts on.
                // A change is known by where it began in the old file, so no two share that.
                let ordered = changes
                    .windows(2)
                    .all(|pair| pair[0].start_line < pair[1].start_line && pair[0].old_start_line < pair[1].old_start_line);
                if changes.len() != count || !ordered {
                    return Self::NoBaseline;
                }
                Self::Ready {
                    turn_id: wire.turn_id,
                    changes: changes.into(),
                    added: u64::try_from(wire.added_lines).unwrap_or(0),
                    removed: u64::try_from(wire.removed_lines).unwrap_or(0),
                }
            }
            _ => Self::NoBaseline,
        }
    }
}

redacted_debug!(MarksAsk, "MarksAsk", full_old_line);
redacted_debug!(LineChange, "LineChange", kind, start_line, line_count, old_line_count);
redacted_debug!(LineMarks, "LineMarks",);

#[cfg(test)]
#[path = "code_marks_tests.rs"]
mod tests;

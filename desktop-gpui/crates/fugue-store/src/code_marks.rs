//! The changed lines of the file in view (FUG-496), as the slot draws them: the mark of a line, the
//! places old lines can be shown, which of them are open, and the rows that makes.
//!
//! Purpose: plain values and rules, with no GPUI. The words for them are the module's: the marks are
//! "changed since the start of the last turn", whoever wrote.
//! Owner: the store layer. Callers: `code_reads` and the Code module.

use std::collections::BTreeSet;
use std::sync::Arc;

use fugue_hostlink::{ChangeKind, LineChange, LineMarks};

/// What a line of the file is marked as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineMark {
    Added,
    Changed,
}

/// One row of a file with its open places: lines of the file count from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeRow {
    Line(u32),
    /// The line `at`, from 0, of the old text of the change that began at `old_start_line`.
    Old {
        old_start_line: u32,
        at: u32,
    },
}

/// What is known of the changes of the file in view.
#[derive(Clone, PartialEq, Eq)]
pub enum FileMarks {
    Ready(ChangedLines),
    /// No baseline is kept: not the same as nothing changed.
    NoBaseline,
    TooLarge,
    Locked,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ChangedLines {
    turn_id: String,
    /// In the order of the file.
    changes: Arc<[LineChange]>,
    added: u64,
    removed: u64,
    /// The `old_start_line` of each change whose old lines are shown. None are until pressed.
    open: BTreeSet<u32>,
}

/// The old lines of a change. There is one even for an empty old line.
fn old_lines(change: &LineChange) -> impl Iterator<Item = &str> {
    change.old_text.split('\n').take(if change.old_line_count == 0 { 0 } else { usize::MAX })
}

fn count(of: usize) -> u32 {
    u32::try_from(of).unwrap_or(u32::MAX)
}

impl ChangedLines {
    pub fn changes(&self) -> &[LineChange] {
        &self.changes
    }

    pub fn added(&self) -> u64 {
        self.added
    }

    pub fn removed(&self) -> u64 {
        self.removed
    }

    /// The lines added and removed, as written beside the path: "+9 −2". `None` when nothing differs.
    pub fn totals(&self) -> Option<String> {
        (!self.changes.is_empty()).then(|| format!("+{} \u{2212}{}", self.added, self.removed))
    }

    /// The change that holds or stands before `line`: the last to start at or before it.
    fn upto(&self, line: u32) -> Option<&LineChange> {
        let after = self.changes.partition_point(|change| change.start_line <= line);
        self.changes.get(after.checked_sub(1)?)
    }

    pub fn mark(&self, line: u32) -> Option<LineMark> {
        let change = self.upto(line).filter(|change| line - change.start_line < change.line_count)?;
        match change.kind {
            ChangeKind::Added => Some(LineMark::Added),
            ChangeKind::Changed => Some(LineMark::Changed),
            ChangeKind::Deleted => None,
        }
    }

    /// The change whose old lines stand before `line`, open or not: where the mark is pressed.
    /// `line` is one past the last for lines deleted at the end.
    pub fn place(&self, line: u32) -> Option<&LineChange> {
        self.upto(line).filter(|change| change.start_line == line && change.old_line_count > 0)
    }

    /// The change that began at `old_start_line`, for its old text.
    pub fn change(&self, old_start_line: u32) -> Option<&LineChange> {
        self.changes.iter().find(|change| change.old_start_line == old_start_line)
    }

    /// The old lines shown for a change.
    pub fn old_lines(&self, old_start_line: u32) -> impl Iterator<Item = &str> {
        self.change(old_start_line).into_iter().flat_map(old_lines)
    }

    pub fn is_open(&self, old_start_line: u32) -> bool {
        self.open.contains(&old_start_line)
    }

    /// Shows the old lines of a change, or hides them again. True when they are shown now.
    pub fn toggle(&mut self, old_start_line: u32) -> bool {
        if self.open.remove(&old_start_line) {
            return false;
        }
        let there = self.change(old_start_line).is_some_and(|change| change.old_line_count > 0);
        there && self.open.insert(old_start_line)
    }

    /// The first line of the change after `line`, from the top again past the last.
    pub fn next(&self, line: u32) -> Option<u32> {
        let after = self.changes.iter().find(|change| change.start_line > line);
        after.or_else(|| self.changes.first()).map(|change| change.start_line)
    }

    /// The first line of the change before `line`, from the bottom again before the first.
    pub fn previous(&self, line: u32) -> Option<u32> {
        let before = self.changes.iter().rev().find(|change| change.start_line < line);
        before.or_else(|| self.changes.last()).map(|change| change.start_line)
    }

    fn opened(&self) -> impl Iterator<Item = (&LineChange, u32)> {
        let open = self.changes.iter().filter(|change| self.is_open(change.old_start_line));
        open.map(|change| (change, count(old_lines(change).count())))
    }

    /// How many rows a file of `lines` lines has with what is open.
    pub fn rows(&self, lines: u32) -> u32 {
        self.opened().fold(lines, |rows, (_, old)| rows.saturating_add(old))
    }

    /// The row at `index`, from 0. It does not look at the end of the file: ask below [`Self::rows`].
    pub fn row(&self, index: u32) -> CodeRow {
        // The old rows above the change that is looked at.
        let mut above = 0;
        for (change, old) in self.opened() {
            let first = change.start_line - 1 + above;
            if index < first {
                break;
            }
            if index < first + old {
                return CodeRow::Old { old_start_line: change.old_start_line, at: index - first };
            }
            above += old;
        }
        CodeRow::Line(index - above + 1)
    }

    /// The index of the row of `line`, for a jump to it.
    pub fn row_of(&self, line: u32) -> u32 {
        let above = self.opened().take_while(|(change, _)| change.start_line <= line).fold(0, |all, (_, old)| all + old);
        line.saturating_sub(1).saturating_add(above)
    }
}

impl FileMarks {
    /// What a read answered, keeping open what was open of the same turn.
    pub(crate) fn read(answer: &LineMarks, before: Option<&Self>) -> Self {
        match answer {
            LineMarks::NoBaseline => Self::NoBaseline,
            LineMarks::TooLarge => Self::TooLarge,
            LineMarks::Locked => Self::Locked,
            LineMarks::Ready { turn_id, changes, added, removed } => {
                let open = match before {
                    Some(Self::Ready(was)) if was.turn_id == *turn_id => {
                        let still = |at: &u32| changes.iter().any(|change| change.old_start_line == *at && change.old_line_count > 0);
                        was.open.iter().copied().filter(still).collect()
                    }
                    _ => BTreeSet::new(),
                };
                let (turn_id, changes) = (turn_id.clone(), Arc::clone(changes));
                Self::Ready(ChangedLines { turn_id, changes, added: *added, removed: *removed, open })
            }
        }
    }
}

#[cfg(test)]
#[path = "code_marks_tests.rs"]
mod tests;

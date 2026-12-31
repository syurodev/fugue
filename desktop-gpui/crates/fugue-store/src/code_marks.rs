//! The changed lines of the file in view (FUG-496), as the slot draws them: where old lines can be
//! shown, which of those places are open, and the steps from change to change.
//!
//! Purpose: plain values and rules, with no GPUI. The words for them are the module's: the marks are
//! "changed since the start of the last turn", whoever wrote.
//! Owner: the store layer. Callers: `code_reads` and the Code module.

use std::collections::BTreeSet;
use std::sync::Arc;

use fugue_hostlink::{LineChange, LineMarks};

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

impl ChangedLines {
    /// `changes` with the old text already had whole: a read asks for one long old text only, and the start of a
    /// turn holds what it held.
    fn keep_whole(&self, changes: &Arc<[LineChange]>) -> Arc<[LineChange]> {
        if !changes.iter().any(|change| change.old_text_cut) {
            return Arc::clone(changes);
        }
        let whole = |change: &LineChange| {
            let was = self.change(change.old_start_line).filter(|was| !was.old_text_cut)?;
            let same = was.old_line_count == change.old_line_count && was.old_text.starts_with(&*change.old_text);
            (change.old_text_cut && same).then(|| was.old_text.clone())
        };
        let kept = changes.iter().map(|change| match whole(change) {
            Some(old_text) => LineChange { old_text, old_text_cut: false, ..change.clone() },
            None => change.clone(),
        });
        kept.collect()
    }

    /// The turn the marks are counted from the start of.
    pub fn turn_id(&self) -> &str {
        &self.turn_id
    }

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

    /// The change that began at `old_start_line`, for its old text.
    pub fn change(&self, old_start_line: u32) -> Option<&LineChange> {
        self.changes.iter().find(|change| change.old_start_line == old_start_line)
    }

    /// The old lines shown for a change.
    pub fn old_lines(&self, old_start_line: u32) -> impl Iterator<Item = &str> {
        self.change(old_start_line).into_iter().flat_map(old_lines)
    }

    /// The first open change whose old text is still only a part, `but` aside.
    pub(crate) fn open_cut(&self, mut but: impl FnMut(u32) -> bool) -> Option<u32> {
        let cut = |at: &u32| self.change(*at).is_some_and(|change| change.old_text_cut);
        self.open.iter().copied().find(|at| cut(at) && !but(*at))
    }

    pub fn is_open(&self, old_start_line: u32) -> bool {
        self.open.contains(&old_start_line)
    }

    /// The line of the file, from 0, that the old lines of `change` are shown above: under the
    /// last line that took their place, and where they were when nothing did.
    pub fn old_above(change: &LineChange) -> u32 {
        change.start_line.saturating_sub(1).saturating_add(change.line_count)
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
}

impl FileMarks {
    /// What a read answered, keeping open what was open of the same turn.
    pub(crate) fn read(answer: &LineMarks, before: Option<&Self>) -> Self {
        match answer {
            LineMarks::NoBaseline => Self::NoBaseline,
            LineMarks::TooLarge => Self::TooLarge,
            LineMarks::Locked => Self::Locked,
            LineMarks::Ready { turn_id, changes, added, removed } => {
                let was = match before {
                    Some(Self::Ready(was)) if was.turn_id == *turn_id => Some(was),
                    _ => None,
                };
                let open = was.map_or_else(BTreeSet::new, |was| {
                    let still = |at: &u32| changes.iter().any(|change| change.old_start_line == *at && change.old_line_count > 0);
                    was.open.iter().copied().filter(still).collect()
                });
                let (turn_id, changes) = (turn_id.clone(), was.map_or_else(|| Arc::clone(changes), |was| was.keep_whole(changes)));
                Self::Ready(ChangedLines { turn_id, changes, added: *added, removed: *removed, open })
            }
        }
    }
}

#[cfg(test)]
#[path = "code_marks_tests.rs"]
mod tests;

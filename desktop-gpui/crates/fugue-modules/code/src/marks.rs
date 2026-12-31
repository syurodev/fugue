//! The changed-line marks of the file in view (FUG-496): what is handed to the code view, the
//! press on a red line, and the steps from one change to the next. The marks are "changed since the
//! start of the last turn", whoever wrote.
//!
//! Owner: the code module (FUG-496). Callers: the slot, as it draws.

use std::collections::HashMap;
use std::rc::Rc;

use fugue_store::{ChangeKind, ChangedLines, FileMarks};
use gpui::{App, Context, SharedString, Window};
use ui_kit::{BarTone, CodeBar, MarkHandlers, Place};

use crate::changes_bar::Step;
use crate::old_block::old_block;
use crate::page_marks::{PageMarks, Press};
use crate::slot::{CodeSlot, TabKey};
use crate::unfold::{OldBlock, Shown, Unfolding};

type Blocks = HashMap<u32, (Shown, SharedString)>;

/// The rows of a tall view: the most a block opens one by one.
const SCREEN_ROWS: u32 = 40;
/// The rows left above a change that was stepped to.
const LEAD: u32 = 3;

/// The last step: the line it went to, counted from 1, and the jump that took the view there.
#[derive(Clone, Copy)]
struct Stepped {
    line: u32,
    reading: bool,
    jump: u64,
}

#[derive(Default)]
pub(crate) struct Marks {
    /// The file and the marks the rest was made from.
    of: Option<(TabKey, FileMarks)>,
    bars: Rc<[CodeBar]>,
    pub(crate) unfolding: Unfolding,
    stepped: Option<Stepped>,
    steps: u64,
}

/// The rows of the file that have a colour, from 0 and in order.
pub(crate) fn bars(lines: &ChangedLines) -> Vec<CodeBar> {
    let coloured = lines.changes().iter().filter(|change| change.line_count > 0);
    let bars = coloured.filter_map(|change| {
        let tone = match change.kind {
            ChangeKind::Added => BarTone::Added,
            ChangeKind::Changed => BarTone::Changed,
            ChangeKind::Deleted => return None,
        };
        let from = change.start_line.saturating_sub(1) as usize;
        Some(CodeBar { rows: from..from + change.line_count as usize, tone })
    });
    bars.collect()
}

/// The places old lines can be shown, each with the blank rows it has this frame.
pub(crate) fn places(lines: &ChangedLines, shown: &[Shown]) -> Vec<Place> {
    let with_old = lines.changes().iter().filter(|change| change.old_line_count > 0);
    let places = with_old.map(|change| {
        let id = change.old_start_line;
        let rows = shown.iter().find(|shown| shown.old_start_line == id).map_or(0, |shown| shown.rows);
        Place { id, row: ChangedLines::old_above(change) as usize, rows, open: lines.is_open(id) }
    });
    places.collect()
}

/// The blocks that are to be open.
fn open_blocks(lines: &ChangedLines) -> Vec<(u32, OldBlock)> {
    let open = lines.changes().iter().filter(|change| lines.is_open(change.old_start_line));
    let blocks = open.map(|change| {
        let id = change.old_start_line;
        (id, OldBlock::new(lines.old_lines(id), change.old_text_cut))
    });
    blocks.collect()
}

/// The line a step goes to from `from`, and the last line of that change.
pub(crate) fn target(lines: &ChangedLines, from: u32, step: Step) -> Option<(u32, u32)> {
    let line = match step {
        Step::Next => lines.next(from),
        Step::Previous => lines.previous(from),
    }?;
    let change = lines.changes().iter().find(|change| change.start_line == line)?;
    Some((line, line.saturating_add(change.line_count.saturating_sub(1))))
}

impl Marks {
    /// Nothing is held of a file that is no longer read: the old text goes with it.
    pub(crate) fn forget(&mut self) {
        self.of = None;
        self.bars = Rc::default();
        self.unfolding.clear();
        self.stepped = None;
    }
}

impl CodeSlot {
    /// Takes the marks of the read in view into what is drawn. True when the file has them.
    fn follow_marks(&mut self) -> bool {
        let now = self.active_key().zip(self.reads.marks());
        let same = match (&self.marks.of, &now) {
            (Some((key, marks)), Some((now_key, now_marks))) => key == now_key && marks == *now_marks,
            (None, None) => true,
            _ => false,
        };
        if !same {
            let other_file = self.marks.of.as_ref().map(|of| &of.0) != now.as_ref().map(|now| &now.0);
            // Another turn has another baseline: a block on its way shut holds text that is not of it.
            let other_turn = matches!(
                (&self.marks.of, &now),
                (Some((_, FileMarks::Ready(was))), Some((_, FileMarks::Ready(is)))) if was.turn_id() != is.turn_id()
            );
            if other_file || other_turn {
                self.marks.unfolding.clear();
                self.marks.stepped = None;
            }
            let now = now.map(|(key, marks)| (key, marks.clone()));
            let ready = now.as_ref().and_then(|(_, marks)| match marks {
                FileMarks::Ready(lines) => Some(lines),
                _ => None,
            });
            self.marks.bars = ready.map(bars).unwrap_or_default().into();
            self.marks.unfolding.set(ready.map(open_blocks).unwrap_or_default());
            self.marks.of = now;
        }
        matches!(self.marks.of, Some((_, FileMarks::Ready(_))))
    }

    /// The places and the open blocks as they stand this frame; `None` for a file with no marks.
    fn frame(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<(Vec<Place>, Blocks)> {
        if !self.follow_marks() {
            return None;
        }
        let shown = self.marks.unfolding.sample(SCREEN_ROWS, window, cx);
        let places = match &self.marks.of {
            Some((_, FileMarks::Ready(lines))) => places(lines, &shown),
            _ => Vec::new(),
        };
        let blocks = shown.into_iter().map(|shown| {
            let text = self.old_text(shown.old_start_line);
            (shown.old_start_line, (shown, text))
        });
        Some((places, blocks.collect()))
    }

    /// What a press on a red line does.
    fn presses(cx: &Context<Self>) -> Press {
        let slot = cx.weak_entity();
        Rc::new(move |id, cx| {
            slot.update(cx, |slot, cx| slot.toggle_old(id, cx)).ok();
        })
    }

    /// Hands the editor the marks as they stand this frame. What is drawn over it comes back, for a
    /// file that has any.
    pub(crate) fn code_marks(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<MarkHandlers> {
        let frame = self.frame(window, cx);
        let ready = frame.is_some();
        let (places, old) = frame.unwrap_or_default();
        let editor = self.editor.as_mut()?;
        editor.text.set_marks(self.marks.bars.clone(), places, cx);
        let press = Self::presses(cx);
        ready.then(|| MarkHandlers {
            block: Rc::new(move |at, _, cx| match old.get(&at.id) {
                Some((shown, text)) => old_block(shown, at, text.clone(), cx),
                None => gpui::IntoElement::into_any_element(gpui::Empty),
            }),
            press: Rc::new(move |id, _, cx: &mut App| press(id, cx)),
        })
    }

    /// The marks of the page in view, and what a press on one of its red lines does.
    pub(crate) fn page_marks(&mut self, window: &mut Window, cx: &mut Context<Self>) -> (Rc<PageMarks>, Press) {
        let frame = self.frame(window, cx);
        // Pieces of an older text are not where the marks say: none are drawn until the new text is read.
        let pieces = self.active_key().and_then(|key| self.readings.get(&key)).and_then(crate::reading::Reading::current);
        let marks = match (frame, pieces) {
            (Some((places, blocks)), Some(pieces)) => PageMarks::new(&pieces, &self.marks.bars, &places, blocks),
            _ => PageMarks::default(),
        };
        (Rc::new(marks), Self::presses(cx))
    }

    /// The old text of a change, as Copy takes it.
    fn old_text(&self, old_start_line: u32) -> SharedString {
        let lines = match self.reads.marks() {
            Some(FileMarks::Ready(lines)) => lines,
            _ => return SharedString::default(),
        };
        lines.change(old_start_line).map(|change| SharedString::from(change.old_text.clone())).unwrap_or_default()
    }

    /// Shows the removed lines of a place, or hides them again.
    pub(crate) fn toggle_old(&mut self, old_start_line: u32, cx: &mut Context<Self>) {
        if self.reads.toggle_old(old_start_line) {
            let cut = match self.reads.marks() {
                Some(FileMarks::Ready(lines)) => lines.change(old_start_line).is_some_and(|change| change.old_text_cut),
                _ => false,
            };
            // Only a part of a long old text comes with the marks: the whole is asked for once it is looked at.
            if cut {
                let command = self.reads.show_all(old_start_line);
                self.store.read(cx).send_code(command);
            }
        }
        cx.notify();
    }

    /// Goes to the next or the previous change, round from the last to the first.
    pub fn step_change(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, FileMarks::Ready(lines))) = &self.marks.of else { return };
        let reading = self.reading();
        let page = self.readings.get(key).filter(|_| reading);
        let editor = self.editor.as_ref().filter(|_| !reading);
        // From the line stepped to while the view has not moved from there: near the end of a file the
        // view stops short of it.
        let stayed = |stepped: &Stepped| {
            let stayed = match editor {
                Some(editor) => editor.text.stayed(stepped.jump, cx),
                None => page.is_some_and(|page| page.stayed(stepped.jump)),
            };
            stepped.reading == reading && stayed
        };
        let from = self.marks.stepped.filter(stayed).map(|stepped| stepped.line).unwrap_or_else(|| {
            let top = match editor {
                Some(editor) => editor.text.first_line(cx),
                None => page.and_then(crate::reading::Reading::line),
            };
            top.unwrap_or(0) + if step == Step::Next { 0 } else { 1 }
        });
        let Some((line, last)) = target(lines, from, step) else { return };
        let key = key.clone();
        self.marks.steps += 1;
        let first = line.saturating_sub(1 + LEAD);
        let jump = if reading {
            self.readings.get_mut(&key).map(|page| {
                // Counted apart from the jumps the grid and the links number, so each lights its lines anew.
                let jump = u64::MAX / 2 - self.marks.steps;
                page.go_to(line, jump);
                jump
            })
        } else {
            self.editor.as_mut().map(|editor| editor.text.go_to(first, (line, last), window, cx))
        };
        self.marks.stepped = jump.map(|jump| Stepped { line, reading, jump });
        cx.notify();
    }
}

#[cfg(test)]
#[path = "marks_tests.rs"]
mod tests;

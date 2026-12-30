//! The unfolding of the old lines at a deleted place (FUG-496): how many rows the block has this
//! frame, and how far the view has to follow when it is above what is looked at. The editor's
//! spacers are whole rows, so the block grows and shrinks row by row on the curve.
//!
//! Purpose: one motion per place. A second press turns it round from where it is, a closing block
//! keeps its lines until it is gone, reduced motion does it at once, and at rest no frame is asked
//! for: all of that is `Retained`.
//! Owner: the code module (FUG-496). Callers: the views of the file, once wired.

use std::rc::Rc;

use gpui::{App, SharedString, Window};
use ui_kit::{content_alpha, fold_room, Retained};

use crate::words;

/// The most old lines a block draws; the rest are reached by Copy.
pub(crate) const MAX_DRAWN: usize = 500;

/// What an open block shows.
#[derive(Clone)]
pub(crate) struct OldBlock {
    pub lines: Rc<[SharedString]>,
    /// The host sent only part of the old text.
    pub cut: bool,
}

impl OldBlock {
    pub fn new<'a>(mut lines: impl Iterator<Item = &'a str>, cut: bool) -> Self {
        let mut drawn: Vec<SharedString> = lines.by_ref().take(MAX_DRAWN).map(|line| words::plain(line).into()).collect();
        let more = lines.count();
        if more > 0 {
            drawn.push(format!("… {more} more lines: Copy has them").into());
        }
        Self { lines: drawn.into(), cut }
    }

    pub fn rows(&self) -> u32 {
        u32::try_from(self.lines.len()).unwrap_or(u32::MAX)
    }
}

/// The rows a block of `total` has at `share` of its way (0 shut, 1 open). A block longer than
/// `screen` rows moves only the last screenful one by one: the rest is below what is seen.
pub(crate) fn rows_at(total: u32, screen: u32, share: f32) -> u32 {
    if share <= 0.0 {
        return 0;
    }
    let steps = total.min(screen.max(1));
    total - steps + (steps as f32 * share.min(1.0)).round() as u32
}

/// The scroll offset (negative downwards, as the editor's) that keeps what is looked at still while
/// a block that starts above the top of the view goes from `before` rows to `after`.
pub(crate) fn held_scroll(scroll_y: f32, row_height: f32, above_view: bool, before: u32, after: u32) -> f32 {
    if above_view {
        scroll_y - (after as f32 - before as f32) * row_height
    } else {
        scroll_y
    }
}

/// One block this frame.
pub(crate) struct Shown {
    /// The change the block is of, by where it began in the old file.
    pub old_start_line: u32,
    pub block: OldBlock,
    pub rows: u32,
    /// How much of its text shows: it comes in after the room and leaves first.
    pub alpha: f32,
}

/// The blocks of the file in view, the closing ones included.
#[derive(Default)]
pub(crate) struct Unfolding {
    blocks: Retained<u32, OldBlock>,
}

impl Unfolding {
    /// Takes the places that are open now. Call when that changes, not each frame.
    pub fn set(&mut self, open: Vec<(u32, OldBlock)>) {
        self.blocks.update(open);
    }

    /// Another file: its blocks have nothing to close over.
    pub fn clear(&mut self) {
        self.blocks.clear();
    }

    pub fn sample(&mut self, screen: u32, window: &mut Window, cx: &mut App) -> Vec<Shown> {
        let still = cx.reduce_motion();
        let held = self.blocks.sample(window, cx);
        let shown = held.into_iter().map(|(held, u)| {
            let total = held.value.rows();
            // Under reduced motion there is no way to go: it is there, or it is not.
            let (rows, alpha) = match (still, held.present) {
                (true, present) => (if present { total } else { 0 }, 1.0),
                (false, _) => (rows_at(total, screen, fold_room(u, cx)), content_alpha(u, cx)),
            };
            Shown { old_start_line: held.key, block: held.value.clone(), rows, alpha }
        });
        shown.collect()
    }
}

#[cfg(test)]
#[path = "unfold_tests.rs"]
mod tests;

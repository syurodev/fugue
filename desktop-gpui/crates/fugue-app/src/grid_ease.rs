//! A layout change made with the pointer (a move, a preset, a drop) fades the slot it placed in (FUG-574); splits and
//! closes move instead (`grid_motion.rs`). Only the opacity moves: the slot has its final place and takes clicks and
//! focus from the first frame. A change made with the keyboard is instant, so only the pointer's paths call in here.

use std::time::Instant;

use fugue_store::{GridModel, SlotId};
use gpui::{App, Context, Styled, Window};
use ui_kit::{appear, fade_time};

use crate::frame::AppFrame;

/// Where each slot stands: its column and row.
pub(crate) fn places(grid: &GridModel) -> Vec<(SlotId, usize, usize)> {
    let columns = grid.columns().iter().enumerate();
    columns.flat_map(|(c, column)| column.rows.iter().enumerate().map(move |(r, cell)| (cell.slot.id, c, r))).collect()
}

/// The slots of `after` that are new or stand somewhere else than in `before`.
pub(crate) fn newly_placed(before: &[(SlotId, usize, usize)], after: &[(SlotId, usize, usize)]) -> Vec<SlotId> {
    after.iter().filter(|place| !before.contains(place)).map(|place| place.0).collect()
}

impl AppFrame {
    pub(crate) fn ease_in(&mut self, slots: impl IntoIterator<Item = SlotId>, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            return;
        }
        let (now, rise) = (Instant::now(), fade_time(cx));
        self.placed.retain(|_, at| now.duration_since(*at) < rise);
        for slot in slots {
            // One still rising goes on: a second change does not blink it.
            self.placed.entry(slot).or_insert(now);
            cx.notify();
        }
    }

    /// `element`, the whole of `slot`, part-way in while it has just been placed.
    pub(crate) fn eased<E: Styled>(&self, slot: SlotId, element: E, window: &mut Window, cx: &App) -> E {
        match self.placed.get(&slot) {
            Some(at) => appear(element, at.elapsed(), Default::default(), fade_time(cx), window, cx),
            None => element,
        }
    }
}

#[cfg(test)]
mod tests {
    use fugue_store::{GridModel, Preset, Split};

    use super::*;

    #[test]
    fn a_preset_eases_only_the_slots_it_adds_or_moves() {
        let mut grid = GridModel::new();
        let first = places(&grid);
        grid.apply_preset(Preset::TwoUp);
        let added = newly_placed(&first, &places(&grid));
        assert_eq!(added.len(), 1);
        assert_ne!(added[0], first[0].0, "the slot that stayed put does not fade");
        let same = places(&grid);
        grid.apply_preset(Preset::TwoUp);
        assert!(newly_placed(&same, &places(&grid)).is_empty());
    }

    #[test]
    fn a_split_adds_one_place() {
        let mut grid = GridModel::new();
        let before = places(&grid);
        let new = grid.split(before[0].0, Split::Down);
        assert_eq!(newly_placed(&before, &places(&grid)).first().copied(), new);
    }
}

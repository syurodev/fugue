//! Dropping a dragged slot on another one (FUG-434): the zone of the target decides between moving beside it,
//! above or below it, or swapping the two. The same limits as every other operation (3 columns, 2 rows) hold; a
//! drop that would break one, or would change nothing, is refused and the grid is left as it was.
//!
//! Purpose: the pure rule behind the grid view's drag highlight and drop, so it is checked without a window.
//! Owner: the store layer. Callers: `fugue-app` (`grid_view.rs` asks `can_drop` while the pointer moves, and
//! `drop_slot` on release).

use super::*;
use crate::grid_types::DropZone;

impl GridModel {
    /// What the grid would look like after the drop; `None` when it is refused.
    fn dropped(&self, source: SlotId, target: SlotId, zone: DropZone) -> Option<GridModel> {
        // A maximized grid shows one slot: restore it before moving anything.
        if self.maximized.is_some() || source == target {
            return None;
        }
        let from = self.position(source)?;
        let to = self.position(target)?;
        let mut next = self.clone();
        match zone {
            DropZone::Center => next.swap(from, to),
            _ => next.relocate(source, target, zone)?,
        }
        next.active = source;
        // A drop that lands the slot where it already was is no move at all.
        (next.layout() != self.layout()).then_some(next)
    }

    fn layout(&self) -> Vec<Vec<SlotId>> {
        self.columns.iter().map(|c| c.rows.iter().map(|cell| cell.slot.id).collect()).collect()
    }

    /// Takes `source` out of its cell (its column goes with it when it was the only slot there, so the limit
    /// below counts what is left) and puts it in a new column beside `target`'s, or in `target`'s column above or
    /// below it. The new column or row takes the average share of the others, then the floor is applied.
    fn relocate(&mut self, source: SlotId, target: SlotId, zone: DropZone) -> Option<()> {
        let (sc, sr) = self.position(source)?;
        let moved = self.columns[sc].rows.remove(sr);
        if self.columns[sc].rows.is_empty() {
            self.columns.remove(sc);
        } else {
            normalize_rows(&mut self.columns[sc]);
        }
        let (tc, tr) = self.position(target)?;
        match zone {
            DropZone::Left | DropZone::Right => {
                if self.columns.len() >= MAX_COLUMNS {
                    return None;
                }
                let share = self.columns.iter().map(|c| c.weight).sum::<f32>() / self.columns.len() as f32;
                let at = if zone == DropZone::Left { tc } else { tc + 1 };
                self.columns.insert(at, Column { weight: share, rows: vec![Cell { slot: moved.slot, weight: 1.0 }] });
                normalize_columns(&mut self.columns);
            }
            DropZone::Top | DropZone::Bottom => {
                let column = &mut self.columns[tc];
                if column.rows.len() >= MAX_ROWS {
                    return None;
                }
                let share = column.rows.iter().map(|c| c.weight).sum::<f32>() / column.rows.len() as f32;
                let at = if zone == DropZone::Top { tr } else { tr + 1 };
                column.rows.insert(at, Cell { slot: moved.slot, weight: share });
                normalize_rows(column);
            }
            DropZone::Center => return None,
        }
        Some(())
    }

    /// True when `drop_slot` with the same arguments would change the grid: the highlight shows only then.
    pub fn can_drop(&self, source: SlotId, target: SlotId, zone: DropZone) -> bool {
        self.dropped(source, target, zone).is_some()
    }

    /// Drops `source` on `target` at `zone`; `source` becomes active. Refused (nothing changes) on itself, while a
    /// slot is maximized, at the column and row limits (counted after the source's emptied column is gone), and
    /// when the slot would land where it is.
    pub fn drop_slot(&mut self, source: SlotId, target: SlotId, zone: DropZone) -> bool {
        match self.dropped(source, target, zone) {
            Some(next) => {
                *self = next;
                true
            }
            None => false,
        }
    }
}

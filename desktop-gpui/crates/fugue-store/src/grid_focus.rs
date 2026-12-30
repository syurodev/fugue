//! Which slot is active, the order they were in, and where a file pressed in a transcript may be shown.

use super::GridModel;
use crate::grid_types::{SlotId, SlotKind, Split};

impl GridModel {
    /// Makes `id` active; while a slot is maximized the maximized one follows, so the active slot is always drawn.
    pub(super) fn activate(&mut self, id: SlotId) {
        self.active = id;
        self.recent.retain(|held| *held != id);
        self.recent.push(id);
        if self.maximized.is_some() {
            self.maximized = Some(id);
        }
    }

    pub fn focus(&mut self, id: SlotId) -> bool {
        if self.slot(id).is_none() {
            return false;
        }
        self.activate(id);
        true
    }

    /// Shows the Code module for a file pressed beside the session in `own`. In order: the slot that already shows it;
    /// the first `Empty` slot; a split of `own`, to the right and else downwards; else the slot focused longest ago
    /// among those `taken` does not keep. `None` when every slot is kept. `own` is never replaced.
    pub fn open_for_file(&mut self, own: SlotId, taken: impl Fn(SlotId) -> bool) -> Option<SlotId> {
        let slots = self.slots();
        if let Some(open) = slots.iter().find(|slot| slot.kind == SlotKind::Code) {
            let id = open.id;
            self.activate(id);
            return Some(id);
        }
        let empty = slots.iter().find(|slot| slot.kind == SlotKind::Empty).map(|slot| slot.id);
        let target = empty.or_else(|| self.split(own, Split::Right)).or_else(|| self.split(own, Split::Down)).or_else(|| {
            // A slot never focused has waited longest.
            let age = |id: &SlotId| self.recent.iter().position(|held| held == id);
            slots.iter().map(|slot| slot.id).filter(|id| *id != own && !taken(*id)).min_by_key(age)
        })?;
        self.open_kind(target, SlotKind::Code);
        Some(target)
    }
}

#[cfg(test)]
#[path = "grid_focus_tests.rs"]
mod tests;

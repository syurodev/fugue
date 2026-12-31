//! Where a subagent run goes (FUG-712): several slots may show runs, so the frame asks which was used last, and where a
//! new one can stand without taking the place of work.

use super::GridModel;
use crate::grid_types::{SlotId, SlotKind, Split};

impl GridModel {
    /// The one of `ids` that was active last; one never active counts as older than any that was.
    pub fn last_active(&self, ids: &[SlotId]) -> Option<SlotId> {
        ids.iter().copied().filter(|id| self.slot(*id).is_some()).max_by_key(|id| self.recent.iter().position(|held| held == id))
    }

    /// Makes a new `Subagents` slot and focuses it. In the order a file's slot is found (`open_for_file`): the first
    /// `Empty` slot; a split of the active one, to the right and else downwards; a split of any other; else the slot
    /// focused longest ago among those `taken` does not keep. `None` when every slot is kept: nothing changes.
    pub fn open_run_slot(&mut self, taken: impl Fn(SlotId) -> bool) -> Option<SlotId> {
        let slots = self.slots();
        let own = self.active;
        let empty = slots.iter().find(|slot| slot.kind == SlotKind::Empty).map(|slot| slot.id);
        let target = empty
            .or_else(|| self.split(own, Split::Right))
            .or_else(|| self.split(own, Split::Down))
            .or_else(|| slots.iter().find_map(|slot| self.split(slot.id, Split::Down)))
            .or_else(|| {
                let age = |id: &SlotId| self.recent.iter().position(|held| held == id);
                slots.iter().map(|slot| slot.id).filter(|id| *id != own && !taken(*id)).min_by_key(age)
            })?;
        self.open_kind(target, SlotKind::Subagents);
        self.activate(target);
        Some(target)
    }
}

#[cfg(test)]
#[path = "grid_runs_tests.rs"]
mod tests;

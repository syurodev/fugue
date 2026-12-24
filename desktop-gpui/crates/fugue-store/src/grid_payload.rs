//! What each File and Memory slot holds (FUG-448). Keyed by the slot's id, so it follows the slot through moves, drops
//! and presets like its session does, and it is dropped when the slot goes away or changes kind.
//!
//! Purpose: the pure rule "one slot per owner", so it is checked without a window.
//! Owner: the store layer. Callers: the file and memory modules through `GridModel`; `grid_restore.rs`.

use std::fmt;

use super::*;

impl GridModel {
    /// What `slot` holds; `None` for a slot that is not a File or Memory slot.
    pub fn payload_in(&self, slot: SlotId) -> Option<&SlotPayload> {
        self.payloads.get(&slot).map(Arc::as_ref)
    }

    /// Makes `target` show `payload`, or focuses the slot that already holds that owner's (its payload is kept).
    /// Refused when the payload is unusable or `target` is unknown.
    pub fn open_payload(&mut self, target: SlotId, payload: SlotPayload) -> Opened {
        if !payload.is_usable() {
            return Opened::Refused;
        }
        let Some((c, r)) = self.position(target) else { return Opened::Refused };
        if let Some(open) = self.payloads.iter().find(|(_, held)| held.same_owner(&payload)).map(|(id, _)| *id) {
            self.activate(open);
            return Opened::Focused(open);
        }
        self.columns[c].rows[r].slot.kind = payload.kind();
        self.payloads.insert(target, Arc::new(payload));
        self.prune_sessions();
        self.activate(target);
        Opened::Opened(target)
    }

    /// Drops the payloads with no slot of their kind left.
    pub(super) fn prune_payloads(&mut self) {
        let slots = self.slots();
        self.payloads.retain(|id, payload| slots.iter().any(|s| s.id == *id && s.kind == payload.kind()));
    }

    /// The payload rules, as the first one that is broken.
    pub(super) fn payloads_consistent(&self) -> Result<(), &'static str> {
        let slots = self.slots();
        let holds = |s: &Slot| self.payload_in(s.id).is_some_and(|p| p.kind() == s.kind);
        if !slots.iter().all(|s| !s.kind.needs_payload() || holds(s)) {
            return Err("a File or Memory slot holds no payload of its kind");
        }
        if !self.payloads.keys().all(|id| slots.iter().any(|s| s.id == *id && s.kind.needs_payload())) {
            return Err("a payload is kept for a slot that cannot have one");
        }
        let held: Vec<&Arc<SlotPayload>> = self.payloads.values().collect();
        if held.iter().enumerate().any(|(i, a)| held[..i].iter().any(|b| a.same_owner(b))) {
            return Err("an owner has two slots");
        }
        Ok(())
    }
}

// The session ids and payloads are never printed; the layout's shape is enough to read a failure.
impl fmt::Debug for GridModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GridModel")
            .field("columns", &self.columns)
            .field("active", &self.active)
            .field("maximized", &self.maximized)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
#[path = "grid_payload_tests.rs"]
mod tests;

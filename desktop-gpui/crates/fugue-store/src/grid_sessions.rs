//! Which session each Session slot shows (FUG-435): a slot shows one session, a session is shown in at most one
//! slot, and a click on a session in the sidebar is placed by the rules below.
//!
//! Purpose: the pure placement rule behind the sidebar's click and Cmd/Ctrl+click, so it is checked without a window.
//! Owner: the store layer. Callers: `fugue-app` (`session_slots.rs`), which tells the store the set of shown sessions.

use super::*;
use crate::grid_types::{Placed, SessionOpening};

impl GridModel {
    /// The session `slot` shows; `None` for a slot that is not a Session slot or shows none yet (the draft's slot).
    pub fn session_in(&self, slot: SlotId) -> Option<&str> {
        self.sessions.get(&slot).map(String::as_str)
    }

    /// The slot that shows `session`.
    pub fn slot_showing(&self, session: &str) -> Option<SlotId> {
        self.slots().into_iter().find(|s| self.session_in(s.id) == Some(session)).map(|s| s.id)
    }

    /// The sessions the Session slots show, in reading order, each once.
    pub fn shown_sessions(&self) -> Vec<String> {
        self.slots().iter().filter_map(|s| self.session_in(s.id).map(str::to_owned)).collect()
    }

    /// The session of the active slot, when the active slot is a Session slot that shows one.
    pub fn active_session(&self) -> Option<&str> {
        self.session_in(self.active)
    }

    /// Makes the Session slot `slot` show `session`, in place of the one it showed. Refused (false) when `slot` is not
    /// a Session slot, or when another slot already shows `session`. The active slot does not change.
    pub fn set_session(&mut self, slot: SlotId, session: &str) -> bool {
        let is_session_slot = self.slot(slot).is_some_and(|s| s.kind == SlotKind::Session);
        if session.is_empty() || !is_session_slot || self.slot_showing(session).is_some_and(|at| at != slot) {
            return false;
        }
        self.sessions.insert(slot, session.to_owned());
        true
    }

    /// The Session slot shows no session any more (a new-session draft takes its place).
    pub fn clear_session(&mut self, slot: SlotId) {
        self.sessions.remove(&slot);
    }

    /// `session` is gone from the host: no slot shows it, and none returns to it.
    pub fn forget_session(&mut self, session: &str) {
        self.sessions.retain(|_, shown| shown != session);
        self.left.retain(|_, left| left != session);
    }

    /// `slot` was opened as another module or as Sessions again: a Session slot shows the session it left, unless
    /// another slot shows that one by now.
    pub(super) fn recall_session(&mut self, slot: SlotId) {
        if self.slot(slot).is_some_and(|s| s.kind == SlotKind::Session) {
            if let Some(session) = self.left.remove(&slot) {
                self.set_session(slot, &session);
            }
        }
    }

    /// Drops what the slots that are gone, or are not Session slots now, showed, and the payloads with no slot of
    /// their kind left. A slot that shows another module now keeps its session aside; a closed one, which may stay
    /// as an Empty slot, does not. Every operation that removes a slot or changes a kind ends here.
    pub(super) fn prune_sessions(&mut self) {
        self.prune_payloads();
        let slots = self.slots();
        let kind = |id: &SlotId| slots.iter().find(|s| s.id == *id).map(|s| s.kind);
        let away = |id: &SlotId| kind(id).is_some_and(|k| !matches!(k, SlotKind::Session | SlotKind::Empty));
        self.left.extend(self.sessions.extract_if(|id, _| kind(id) != Some(SlotKind::Session)));
        self.left.retain(|id, _| away(id));
    }

    /// The slot a session that is not shown yet goes to when it opens beside the active one: the first `Empty`
    /// slot, else a split to the right of the active slot; `None` at the limits.
    fn beside_slot(&mut self, avoid: Option<SlotId>) -> Option<SlotId> {
        match self.slots().iter().find(|s| s.kind == SlotKind::Empty && Some(s.id) != avoid) {
            Some(empty) => Some(empty.id),
            None => self.split(self.active, Split::Right),
        }
    }

    /// Makes `slot` a Session slot that shows nothing yet and activates it.
    fn open_session_slot(&mut self, slot: SlotId) {
        if let Some((c, r)) = self.position(slot) {
            self.columns[c].rows[r].slot.kind = SlotKind::Session;
        }
        self.clear_session(slot);
        self.prune_sessions();
        self.activate(slot);
    }

    /// A Session slot for a new-session draft: the active slot when it is a Session slot, else one made beside the
    /// active slot (`Plain` order: an Empty slot, a split to the right, and as a last resort the active slot
    /// itself). The slot shows no session.
    pub fn session_slot_for_draft(&mut self) -> SlotId {
        if self.active_kind() == SlotKind::Session {
            self.clear_session(self.active);
            return self.active;
        }
        let slot = self.beside_slot(None).unwrap_or(self.active);
        self.open_session_slot(slot);
        slot
    }

    /// Like `place_session`, but the active slot stays what it was: the session opens (or is already shown) without
    /// taking the user's place, so the sidebar highlight and the keys stay where they are. It never takes the active
    /// slot itself, even an Empty one: another Empty slot, else a split.
    pub fn place_session_quietly(&mut self, session: &str, how: SessionOpening) -> Placed {
        let before = self.active;
        let placed = self.place(session, how, Some(before));
        if placed != Placed::Refused {
            self.activate(before);
        }
        placed
    }

    /// Brings `session` to the grid. A session that is shown is focused, never shown twice; otherwise `how` decides.
    pub fn place_session(&mut self, session: &str, how: SessionOpening) -> Placed {
        self.place(session, how, None)
    }

    /// `avoid` is a slot that must not take the session.
    fn place(&mut self, session: &str, how: SessionOpening, avoid: Option<SlotId>) -> Placed {
        if session.is_empty() {
            return Placed::Refused;
        }
        if let Some(slot) = self.slot_showing(session) {
            self.activate(slot);
            return Placed::Focused(slot);
        }
        if how == SessionOpening::Plain && self.active_kind() == SlotKind::Session {
            let slot = self.active;
            self.set_session(slot, session);
            return Placed::Replaced(slot);
        }
        let slot = match how {
            SessionOpening::Beside => self.beside_slot(avoid),
            SessionOpening::Plain => Some(self.beside_slot(avoid).unwrap_or(self.active)),
        };
        let Some(slot) = slot else { return Placed::Refused };
        self.open_session_slot(slot);
        self.set_session(slot, session);
        Placed::Opened(slot)
    }
}

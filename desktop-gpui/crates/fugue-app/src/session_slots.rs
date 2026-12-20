//! Session slots (FUG-435): the part of the frame that decides which session each Session slot shows, tells the store
//! which sessions are shown, and routes the sidebar's click, the New session button and a draft that started its session.
//!
//! The slot -> session mapping lives in `GridModel` (`grid_sessions.rs`), so it follows the slot through moves, drops
//! and presets. The store holds one pane per shown session; this file keeps the two in step after every grid change.

use fugue_module_session::Composer;
use fugue_store::{Placed, SessionOpening, SlotId, SlotKind};
use gpui::{Context, Entity};

use crate::frame::AppFrame;
use crate::session_views::SessionViews;

impl AppFrame {
    /// The views of the session `slot` shows.
    pub(crate) fn slot_views(&self, slot: SlotId) -> Option<&SessionViews> {
        self.session_views.get(self.grid.session_in(slot)?)
    }

    /// The composer that takes the keyboard when `slot` is focused: the draft's in the slot that draws the draft,
    /// else the one of the session the slot shows.
    pub(crate) fn slot_composer(&self, slot: SlotId) -> Option<&Entity<Composer>> {
        if self.draft_slot == Some(slot) {
            return Some(&self.draft_composer);
        }
        self.slot_views(slot).map(|views| &views.composer)
    }

    /// Brings the store in step with the grid: the draft is dropped when its slot is gone or took a session, the set of
    /// shown sessions is told when it changed (a set over the link's cap is refused by the store before it reaches
    /// the link, and says so), and the sidebar highlights the session of the active Session slot, or none.
    pub(crate) fn sync_sessions(&mut self, cx: &mut Context<Self>) {
        if let Some(slot) = self.draft_slot {
            let drawing = self.grid.slot(slot).is_some_and(|s| s.kind == SlotKind::Session) && self.grid.session_in(slot).is_none();
            if !drawing {
                self.draft_slot = None;
                self.store.update(cx, |store, cx| store.close_draft(cx));
            }
        }
        // A shown session the host stopped listing (deleted or archived) leaves its slot with the placeholder.
        for gone in self.store.update(cx, |store, cx| store.reap_gone_sessions(cx)) {
            if let Some(slot) = self.grid.slot_showing(&gone) {
                self.grid.clear_session(slot);
            }
        }
        // The slots' set of sessions, not their order: a swap, a drag or a preset that only reorders tells nothing.
        let mut shown = self.grid.shown_sessions();
        shown.sort();
        if shown != self.shown_pushed {
            self.shown_pushed = shown.clone();
            self.store.update(cx, |store, cx| store.show_sessions(&shown, cx));
        }
        let lit = self.grid.active_session().map(str::to_owned);
        self.store.update(cx, |store, cx| store.highlight(lit.as_deref(), cx));
        self.save_layout(cx);
    }

    /// After any change of the grid: the store follows, and the frame is drawn again.
    pub(crate) fn grid_changed(&mut self, cx: &mut Context<Self>) {
        self.touch_layout(cx);
        self.sync_sessions(cx);
        cx.notify();
    }

    /// The first session the sidebar lists (or the demo's) is shown once, in the Session slot that has none. The caller
    /// syncs the store afterwards.
    pub(crate) fn adopt_first_session(&mut self, cx: &mut Context<Self>) {
        let Some(first) = self.store.read(cx).selected().map(str::to_owned) else { return };
        if self.first_adopted {
            return;
        }
        self.first_adopted = true;
        let slot = self.grid.active();
        if self.draft_slot.is_none() && self.grid.shown_sessions().is_empty() && self.grid.active_kind() == SlotKind::Session {
            self.grid.set_session(slot, &first);
        }
    }

    /// The user opened a session from the sidebar. A session that is shown is focused; otherwise a plain click
    /// replaces the session of the active Session slot (or opens beside, as the rules in `GridModel::place_session`
    /// say), and Cmd/Ctrl+click opens it beside the active slot, refused with no change at the grid's limits.
    /// Focus stays in the tree.
    /// True when the session now has a slot (focused, replaced into or opened); false when refused.
    pub(crate) fn session_row_opened(&mut self, session_id: &str, beside: bool, cx: &mut Context<Self>) -> bool {
        if self.gated(cx) {
            return false;
        }
        let how = if beside { SessionOpening::Beside } else { SessionOpening::Plain };
        match self.grid.place_session(session_id, how) {
            Placed::Refused => false,
            Placed::Focused(_) | Placed::Replaced(_) | Placed::Opened(_) => {
                self.grid_changed(cx);
                true
            }
        }
    }

    /// The sidebar's New session: the draft is drawn in the active Session slot, or in a Session slot made beside
    /// the active one. A draft already open is focused, because there is one draft per window.
    pub(crate) fn new_session(&mut self, cx: &mut Context<Self>) {
        if self.gated(cx) {
            return;
        }
        if let Some(slot) = self.draft_slot.filter(|slot| self.grid.focus(*slot)) {
            self.focus_request = true;
            self.draft_slot = Some(slot);
            self.grid_changed(cx);
            return;
        }
        // Ask the store first: with no workspace known there is no draft, and the grid is left as it is.
        if !self.store.read(cx).can_open_draft() {
            return;
        }
        let slot = self.grid.session_slot_for_draft();
        if self.store.update(cx, |store, cx| store.open_draft(cx)) {
            self.draft_slot = Some(slot);
        }
        self.focus_request = true;
        self.grid_changed(cx);
    }

    /// A draft started its session: the slot that drew the draft shows it now, and the keyboard follows it into that
    /// slot's composer if the user is still there. If the draft's slot is gone (the user put another session in it
    /// before the host answered), the session opens beside the active slot without taking focus or replacing anything;
    /// at the grid's limits it is not opened, and stays in the sidebar.
    pub(crate) fn draft_started(&mut self, session_id: &str, cx: &mut Context<Self>) {
        match self.draft_slot.take() {
            Some(slot) if self.grid.set_session(slot, session_id) => self.focus_request = self.grid.active() == slot,
            _ => {
                self.grid.place_session_quietly(session_id, SessionOpening::Beside);
            }
        }
        self.grid_changed(cx);
    }

    /// The rail's Sessions button: the active slot if it is a Session slot, else the first Session slot, else a Session
    /// slot in place of the active one.
    pub(crate) fn open_session_module(&mut self, cx: &mut Context<Self>) {
        if self.gated(cx) {
            return;
        }
        let first = self.grid.slots().into_iter().find(|s| s.kind == SlotKind::Session);
        match (self.grid.active_kind(), first) {
            (SlotKind::Session, _) => {}
            (_, Some(slot)) => {
                self.grid.focus(slot.id);
            }
            (_, None) => {
                self.grid.open_kind(self.grid.active(), SlotKind::Session);
            }
        }
        self.focus_request = true;
        self.grid_changed(cx);
    }
}

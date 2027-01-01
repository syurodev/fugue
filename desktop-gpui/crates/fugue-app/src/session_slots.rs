//! Session slots (FUG-435): the part of the frame that decides which session each Session slot shows, tells the store
//! which sessions are shown, and routes the sidebar's click, the New session button and a draft that started its session.
//!
//! The slot -> session mapping lives in `GridModel` (`grid_sessions.rs`), so it follows the slot through moves, drops
//! and presets. The store holds one pane per shown session; this file keeps the two in step after every grid change.

use fugue_module_session::{Arrival, Composer};
use fugue_store::{Placed, SessionOpening, SlotId, SlotKind};
use gpui::{App, Context, Entity, SharedString, Window};

use crate::frame::AppFrame;
use crate::session_views::SessionViews;

impl AppFrame {
    /// The workspace a new secret can be scoped to: the active slot's session's, else the first one that has an id.
    pub(crate) fn vault_workspace(&self, cx: &App) -> Option<(String, String)> {
        let store = self.store.read(cx);
        let tree = store.tree();
        let own = self.window_state.read(cx).highlighted().and_then(|id| tree.find_session(id)).map(|(ws, _)| ws);
        own.filter(|ws| !ws.id.is_empty())
            .or_else(|| tree.workspaces().iter().find(|ws| !ws.id.is_empty()))
            .map(|ws| (ws.id.clone(), ws.name.clone()))
    }

    /// The Vault slot was opened: for `workspace`, else the one a new secret can be scoped to.
    pub(crate) fn vault_opened(&mut self, workspace: Option<&str>, read: bool, cx: &mut Context<Self>) {
        let named = workspace.and_then(|id| {
            let workspaces = self.store.read(cx).tree().workspaces();
            workspaces.iter().find(|ws| ws.id == id).map(|ws| (ws.id.clone(), ws.name.clone()))
        });
        let workspace = named.or_else(|| self.vault_workspace(cx));
        self.vault_slot.update(cx, |view, cx| {
            view.set_workspace(workspace, cx);
            if read {
                view.opened(cx);
            }
        });
    }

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

    /// Cmd/Ctrl+Shift+M: the agent panel of the active slot's composer.
    pub(crate) fn toggle_agent_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(composer) = self.slot_composer(self.grid.active()).cloned() {
            composer.update(cx, |composer, cx| composer.toggle_agent_panel(window, cx));
        }
    }

    /// Brings the store in step with the grid: the draft is dropped when its slot is gone or took a session, the set of
    /// shown sessions is told when it changed (a set over the link's cap is refused by the store before it reaches
    /// the link, and says so), and the sidebar highlights the session of the active Session slot, or none.
    pub(crate) fn sync_sessions(&mut self, cx: &mut Context<Self>) {
        if let Some(slot) = self.draft_slot {
            let drawing = self.grid.slot(slot).is_some_and(|s| s.kind == SlotKind::Session) && self.grid.session_in(slot).is_none();
            if !drawing {
                self.draft_slot = None;
                self.window_state.update(cx, |window, cx| window.close_draft(cx));
            }
        }
        // A shown session the host stopped listing (deleted or archived) leaves its slot, in every window, with the
        // placeholder (`sessions_gone`).
        self.store.update(cx, |store, cx| store.reap_gone_sessions(cx));
        // The slots' set of sessions, not their order: a swap, a drag or a preset that only reorders tells nothing.
        let mut shown = self.grid.shown_sessions();
        shown.sort();
        let runs = self.run_sessions();
        if shown != self.shown_pushed || runs != self.runs_pushed {
            let key = self.window_state.read(cx).key();
            let taken = self.store.update(cx, |store, cx| store.show_with_runs(key, &shown, &runs, cx));
            if taken.is_err() {
                // The union of every window's sessions would pass the cap: the store changed nothing and shows the banner, and
                // this window's grid goes back to the last one the store took, so no slot shows a session nobody follows.
                self.grid = self.grid_accepted.clone();
                self.slot_focus.retain(|id, _| self.grid.slot(*id).is_some());
                self.draft_slot = self.draft_slot.filter(|slot| self.grid.slot(*slot).is_some());
                cx.notify();
                return;
            }
            (self.shown_pushed, self.runs_pushed) = (shown, runs);
        }
        // Only now: a refused set puts the grid back, and the runs it holds with it.
        self.prune_run_slots();
        if self.give_way(cx) {
            return self.sync_sessions(cx);
        }
        self.grid_accepted = self.grid.clone();
        let lit = self.grid.active_session().map(str::to_owned);
        self.window_state.update(cx, |window, cx| window.set_highlight(lit.as_deref(), cx));
        self.save_layout(cx);
    }

    /// The host stopped listing these sessions: any slot of this window that shows one falls back to its placeholder.
    pub(crate) fn sessions_gone(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let mut cleared = self.forget_runs(ids);
        for id in ids {
            cleared |= self.grid.slot_showing(id).is_some();
            self.grid.forget_session(id);
        }
        if cleared {
            self.grid_changed(cx);
        }
    }

    /// After any change of the grid: the store follows, and the frame is drawn again.
    pub(crate) fn grid_changed(&mut self, cx: &mut Context<Self>) {
        self.touch_layout(cx);
        self.sync_sessions(cx);
        self.sync_modules(cx);
        cx.notify();
    }

    /// The first session the sidebar lists (or the demo's) is shown once, in the Session slot that has none. The caller
    /// syncs the store afterwards.
    pub(crate) fn adopt_first_session(&mut self, cx: &mut Context<Self>) {
        if self.first_adopted {
            return;
        }
        let Some(first) = self.store.read(cx).selected().map(str::to_owned) else { return };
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
        self.new_session_in(None, cx);
    }

    /// `new_session`, in this workspace when a workspace's row asked (also for a draft that is open already).
    pub(crate) fn new_session_in(&mut self, workspace: Option<&str>, cx: &mut Context<Self>) {
        let open = |window: &mut fugue_store::WindowState, cx: &mut Context<fugue_store::WindowState>| match workspace {
            Some(id) => window.open_draft_in(id.to_owned(), cx),
            None => window.open_draft(cx),
        };
        if self.gated(cx) {
            return;
        }
        if let Some(slot) = self.draft_slot.filter(|slot| self.grid.focus(*slot)) {
            self.focus_request = true;
            self.draft_slot = Some(slot);
            if workspace.is_some() {
                self.window_state.update(cx, open);
            }
            self.grid_changed(cx);
            return;
        }
        // Ask the store first: with no workspace known there is no draft, and the grid is left as it is.
        if workspace.is_none() && !self.window_state.read(cx).can_open_draft(cx) {
            return;
        }
        let slot = self.grid.session_slot_for_draft();
        if self.window_state.update(cx, open) {
            self.draft_slot = Some(slot);
        }
        self.focus_request = true;
        self.grid_changed(cx);
    }

    /// The stopped banner's New session: a draft in the workspace of that session with its vendor, model, effort and root
    /// picked. It opens as the sidebar's New session does (the active Session slot, or one beside it, or the draft that is
    /// open already), and the choice is given to the draft either way.
    pub(crate) fn new_session_like(&mut self, choice: fugue_store::DraftChoice, cx: &mut Context<Self>) {
        if self.gated(cx) {
            return;
        }
        let existing = self.draft_slot.filter(|slot| self.grid.focus(*slot));
        let slot = existing.unwrap_or_else(|| self.grid.session_slot_for_draft());
        if self.window_state.update(cx, |window, cx| window.open_draft_like(choice, cx)) {
            self.draft_slot = Some(slot);
        }
        self.focus_request = true;
        self.grid_changed(cx);
    }

    /// A draft started its session: the slot that drew the draft shows it now, and the keyboard follows it into that
    /// slot's composer if the user is still there. If the draft's slot is gone (the user put another session in it
    /// before the host answered), the session opens beside the active slot without taking focus or replacing anything;
    /// at the grid's limits it is not opened, and stays in the sidebar.
    pub(crate) fn draft_started(&mut self, session_id: &str, accepted: bool, cx: &mut Context<Self>) {
        match self.draft_slot.take() {
            Some(slot) if self.grid.set_session(slot, session_id) => {
                self.focus_request = self.grid.active() == slot;
                // A first prompt the host did not take moves nothing: the session opens with the text kept.
                self.arrival = accepted.then(|| self.departure(cx)).flatten().map(|arrival| (session_id.to_owned(), arrival));
            }
            _ => {
                self.grid.place_session_quietly(session_id, SessionOpening::Beside);
            }
        }
        self.grid_changed(cx);
    }

    /// Where the draft's composer stands, and the workspace named over it.
    fn departure(&self, cx: &App) -> Option<Arrival> {
        let from_bottom = self.draft_composer.read(cx).departure()?;
        let draft = self.window_state.read(cx).draft_composer().read(cx).state().draft();
        let workspace = draft.map(|d| SharedString::from(d.workspace_name.clone())).unwrap_or_default();
        Some(Arrival { from_bottom, workspace })
    }

    /// The rail's Sessions button: the active slot if it is a Session slot, else the first Session slot, else a Session
    /// slot in place of the active one, on the session that slot showed last.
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
        let recalled = self.grid.active_session().map(str::to_owned);
        self.focus_request = true;
        self.grid_changed(cx);
        // The windows together follow as many sessions as they may, so the grid went back: Sessions opens without it.
        if let Some(session) = recalled.filter(|_| self.grid.active_kind() != SlotKind::Session) {
            self.grid.forget_session(&session);
            self.grid.open_kind(self.grid.active(), SlotKind::Session);
            self.grid_changed(cx);
        }
    }
}

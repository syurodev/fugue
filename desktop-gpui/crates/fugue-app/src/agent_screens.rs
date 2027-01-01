//! What an agent asks the app to show, on the frame's side (FUG-514). It serves every module and names none outside
//! the table.
//!
//! To let an agent open screens of a module:
//! 1. Implement `fugue_store::AgentScreen` for the view of the module's slot: the ids of its screens in the host's
//!    registry, the slot they are drawn in, `show` (`request.screen` says which), `holds_unsaved`, `lock`, and `saved`
//!    where the module can say the old value of a field.
//! 2. Add one line to `table` below: `screen(&frame.<that view>)`.
//! 3. If the module must do something when its slot is opened, its line is in `slot_opened`, which a press uses too.
//!
//! The rest is done here and in the store (`AgentStore`): the window's watch of the workspace it shows, the expiry,
//! newest wins, the vault lock, the slot and its workspace, the yes that is asked before unsaved work or a saved item
//! the session did not open is touched, and the no. A request the host pushes never takes the keyboard, closes or
//! replaces nothing and raises no window; one the user pressed for (a card) opens as a press does. With two windows on
//! one workspace, the window whose watch is newest gets what is pushed, which need not be the one in use.

use std::rc::Rc;

use fugue_store::{AgentEvent, AgentLoad, AgentRequest, AgentScreen, AskReason, Opened, SlotKind, Split};
use gpui::{App, Context, Entity, SharedString, Window};

use crate::frame::AppFrame;
use crate::modules::has_view;

const GONE: &str = "This request is no longer waiting.";
const UNREAD: &str = "The request could not be read.";
const UNKNOWN: &str = "This version cannot show what the agent asked for.";
const MAKE_ROOM: &str = "An agent wants to show something. Make room for it.";

type Show = Box<dyn Fn(AgentRequest, &mut Window, &mut App)>;
type Unsaved = Box<dyn Fn(&AgentRequest, &App) -> bool>;
type Saved = Box<dyn Fn(&AgentRequest, &str, &App) -> Option<SharedString>>;

/// A registered view, and what it draws.
pub(crate) struct Screen {
    ids: &'static [&'static str],
    kind: SlotKind,
    show: Show,
    holds_unsaved: Unsaved,
    saved: Saved,
    lock: Box<dyn Fn(&mut App)>,
}

// The line of the first module's view in `table` is its first caller outside the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn screen<S: AgentScreen>(view: &Entity<S>) -> Rc<Screen> {
    let (shown, held, asked, locked) = (view.clone(), view.clone(), view.clone(), view.clone());
    Rc::new(Screen {
        ids: S::IDS,
        kind: S::SLOT,
        show: Box::new(move |request, window, cx| shown.update(cx, |view, cx| view.show(request, window, cx))),
        holds_unsaved: Box::new(move |request, cx| held.read(cx).holds_unsaved(request, cx)),
        saved: Box::new(move |request, field, cx| asked.read(cx).saved(request, field, cx)),
        lock: Box::new(move |cx| locked.update(cx, |view, cx| view.lock(cx))),
    })
}

/// The views an agent can open screens of: one line per view. No module has one yet, so a watch names no screen, and
/// the host tells an agent that this app cannot show it (rather than that no window is open).
fn table(_frame: &AppFrame) -> Vec<Rc<Screen>> {
    Vec::new()
}

/// An id that two lines of the table, or one view twice, registered: only the first would ever be shown.
#[cfg(test)]
fn twice(screens: &[Rc<Screen>]) -> Option<&'static str> {
    let mut seen = std::collections::BTreeSet::new();
    screens.iter().flat_map(|screen| screen.ids).copied().find(|id| !seen.insert(*id))
}

/// What the frame keeps for this.
#[derive(Default)]
pub(crate) struct AgentScreens {
    pub(crate) screens: Vec<Rc<Screen>>,
    /// The vault's state as last looked at (its incarnation and revision).
    epoch: Option<(String, u64)>,
}

impl AgentScreens {
    /// The view that draws `id`, when this version draws its slot.
    fn of(&self, id: &str) -> Option<Rc<Screen>> {
        self.screens.iter().find(|screen| has_view(screen.kind) && screen.ids.contains(&id)).cloned()
    }

    fn ids(&self) -> Vec<&'static str> {
        self.screens.iter().filter(|screen| has_view(screen.kind)).flat_map(|screen| screen.ids).copied().collect()
    }
}

impl AppFrame {
    /// Registers the screens and starts following what the window's requests do.
    pub(crate) fn watch_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agent.screens = table(self);
        let requests = self.window_state.read(cx).agent().clone();
        cx.observe_in(&requests, window, |this, _, window, cx| this.take_requests(window, cx)).detach();
        cx.subscribe(&requests, |this, _, event: &AgentEvent, cx| {
            let words = match event {
                AgentEvent::Gone { .. } => GONE,
                AgentEvent::Unread { .. } => UNREAD,
            };
            this.warn(words, cx);
        })
        .detach();
        // The stored layout may be read with nothing to restore, which no grid change follows.
        cx.observe(&self.layout.clone(), |this, _, cx| this.sync_agent(cx)).detach();
        self.sync_agent(cx);
    }

    /// After a change of the grid, the store, the saved layout or the vault: the watch follows the workspace the window
    /// shows, and a request that waits for its slot looks again.
    pub(crate) fn sync_agent(&mut self, cx: &mut Context<Self>) {
        let requests = self.window_state.read(cx).agent().clone();
        let epoch = self.store.read(cx).vault().read(cx).state().epoch();
        // A lock, also one that was opened again before any frame: nothing was handed out before the first status.
        if self.agent.epoch.replace(epoch.clone()).is_some_and(|before| before != epoch && before != Default::default()) {
            for screen in &self.agent.screens {
                (screen.lock)(cx);
            }
            requests.update(cx, |requests, cx| requests.vault_changed(cx));
        }
        // Behind the gate nothing can be shown, and a slot opened before the stored layout is restored would give that
        // up. Neither watches: the agent is told that no window is open.
        let waits = self.gated(cx) || !self.layout.read(cx).restore_settled();
        let workspace = if waits { None } else { self.agent_workspace(cx) };
        let ids = self.agent.ids();
        requests.update(cx, |requests, cx| {
            requests.watch(workspace.as_deref(), &ids, cx);
            if requests.waiting().next().is_some() {
                cx.notify();
            }
        });
    }

    /// The workspace the window shows: that of the active slot's draft, else of the session the person is on or left
    /// last, else the one in view.
    fn agent_workspace(&self, cx: &Context<Self>) -> Option<String> {
        let window = self.window_state.read(cx);
        let watched = window.agent().read(cx).watched().map(str::to_owned);
        let tree = self.store.read(cx).tree();
        // Before the host's first list, and while the link is down, nothing new is known.
        if !tree.listed() {
            return watched;
        }
        let listed = |id: &str| !id.is_empty() && tree.workspaces().iter().any(|ws| ws.id == id);
        let draft = window.draft().filter(|id| self.draft_slot == Some(self.grid.active()) && listed(id));
        if let Some(workspace) = draft {
            return Some(workspace.to_owned());
        }
        let session = self.person_session();
        let own = session.and_then(|session| self.session_workspace(session, cx));
        // A session whose place is not known yet (one that just started) leaves the watch where it is.
        let stays = session.is_some() && watched.as_deref().is_some_and(listed);
        own.or_else(|| watched.filter(|_| stays)).or_else(|| self.vault_workspace(cx).map(|(id, _)| id))
    }

    /// The old value of `field` for the request, as its module says it.
    // The view that compares old and new (FUG-515) is its first caller outside the tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn agent_saved(&self, request: &AgentRequest, field: &str, cx: &App) -> Option<SharedString> {
        (self.agent.of(&request.screen)?.saved)(request, field, cx)
    }

    /// True while a slot of `kind` is drawn: there is one, and none stands maximized over it.
    fn on_screen(&self, kind: SlotKind) -> bool {
        self.grid.is_open(kind) && (self.grid.maximized().is_none() || self.grid.active_kind() == kind)
    }

    /// New requests get their slot; then every request whose screen is on screen goes to it, or waits for a yes.
    fn take_requests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gated(cx) {
            return;
        }
        let requests = self.window_state.read(cx).agent().clone();
        let unplaced: Vec<(String, String, bool)> =
            requests.read(cx).unplaced().map(|(request, pressed)| (request.request_id.clone(), request.screen.clone(), pressed)).collect();
        for (request_id, screen, pressed) in unplaced {
            // One of a screen this app does not have is said below.
            let Some(kind) = self.agent.of(&screen).map(|screen| screen.kind) else { continue };
            if pressed {
                self.press_for_agent(kind, window, cx);
            } else {
                self.open_for_agent(kind, window, cx);
            }
            // Without a slot it is tried again at each later change of the grid, until it runs out.
            if self.grid.is_open(kind) {
                requests.update(cx, |requests, _| requests.placed(&request_id));
            }
            if !self.on_screen(kind) && requests.update(cx, |requests, _| requests.tell(&request_id)) {
                self.warn(MAKE_ROOM, cx);
            }
        }
        let waiting: Vec<_> = requests.read(cx).waiting().map(|(request, yes, pressed)| (request.clone(), yes, pressed)).collect();
        for (request, yes, pressed) in waiting {
            let request_id = request.request_id.clone();
            let Some(screen) = self.agent.of(&request.screen) else {
                requests.update(cx, |requests, cx| requests.take(&request_id, cx));
                self.warn(UNKNOWN, cx);
                continue;
            };
            if !self.on_screen(screen.kind) {
                continue;
            }
            // Asked here, after what came before it was shown.
            let replace = yes == Some(AskReason::Unsaved) || !(screen.holds_unsaved)(&request, cx);
            // The slot goes to the request's workspace, but not from under work that is not saved.
            if replace {
                let read = pressed || request.load == AgentLoad::Auto;
                self.move_for_agent(screen.kind, &request.workspace_id, read, cx);
            }
            let saved_item = !request.draft.is_empty() && !request.target.is_empty();
            let ask = match replace {
                false => Some(AskReason::Unsaved),
                true => (yes.is_none() && saved_item && !request.opened_by_session).then_some(AskReason::SavedItem),
            };
            if let Some(reason) = ask {
                requests.update(cx, |requests, cx| requests.ask(&request_id, reason, cx));
                continue;
            }
            let taken = requests.update(cx, |requests, cx| {
                let taken = requests.take(&request_id, cx)?;
                requests.record_shown(&taken, cx);
                Some(taken)
            });
            if let Some(request) = taken {
                (screen.show)(request, window, cx);
            }
        }
    }

    /// The module's step on opening, for the request's workspace, as a press from a session there would take it.
    fn move_for_agent(&mut self, kind: SlotKind, workspace_id: &str, read: bool, cx: &mut Context<Self>) {
        let listed = self.store.read(cx).tree().workspaces().iter().any(|ws| ws.id == workspace_id);
        self.slot_opened(kind, listed.then(|| workspace_id.to_owned()), None, read, cx);
        self.save_layout(cx);
        cx.notify();
    }

    /// The user pressed for it: the slot opens and takes the keyboard as for any press, replacing the active one when
    /// the grid is full.
    fn press_for_agent(&mut self, kind: SlotKind, window: &mut Window, cx: &mut Context<Self>) {
        self.travel_press(window, cx, |this, cx| {
            if this.grid.open_beside_active(kind) != Opened::Refused {
                this.focus_request = true;
                this.grid_changed(cx);
            }
        });
    }

    /// Opens the slot of `kind` when it is not there: in an Empty slot, else beside the active one, else under one that
    /// has room. The active slot stays the active one and keeps the keyboard. Nothing is replaced or closed, and a
    /// maximized slot stays as it is.
    fn open_for_agent(&mut self, kind: SlotKind, window: &mut Window, cx: &mut Context<Self>) {
        // A kind the grid refuses would leave the slot made for it empty.
        if kind == SlotKind::Empty || kind.needs_payload() || self.grid.is_open(kind) || self.grid.maximized().is_some() {
            return;
        }
        let active = self.grid.active();
        let slots = self.grid.slots();
        // Not the Empty slot that holds the keyboard: its buttons would go from under it.
        let free = slots.iter().find(|slot| slot.kind == SlotKind::Empty && !self.slot_holds_focus(slot.id, window, cx));
        let free = free.map(|slot| slot.id);
        let besides = [(active, Split::Right), (active, Split::Down)];
        let mut rooms = besides.into_iter().chain(slots.iter().map(|slot| (slot.id, Split::Down)));
        let room = rooms.find(|(id, split)| self.grid.can_split(*id, *split));
        if free.is_none() && room.is_none() {
            return;
        }
        // The grid moves as for a press, so that it is seen where the slot came from.
        self.travel(true, active, window, cx, |this, cx| {
            let target = free.or_else(|| room.and_then(|(id, split)| this.grid.split(id, split)));
            if let Some(target) = target {
                this.grid.open_kind(target, kind);
                this.grid.focus(active);
                this.grid_changed(cx);
            }
        });
    }
}

#[cfg(test)]
#[path = "agent_screens_rig.rs"]
mod rig;

#[cfg(test)]
#[path = "agent_screens_slot_tests.rs"]
mod slot_tests;
#[cfg(test)]
#[path = "agent_screens_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "agent_screens_answer_tests.rs"]
mod answer_tests;

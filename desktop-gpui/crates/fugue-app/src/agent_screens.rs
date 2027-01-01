//! What an agent asks the app to show, on the frame's side (FUG-514). It serves every module and names none outside
//! the table.
//!
//! To let an agent open a screen of a module:
//! 1. Implement `fugue_store::AgentScreen` for the view of the module's slot: the screen's id in the host's registry,
//!    the slot it is drawn in, `show`, `holds_unsaved` and `lock`.
//! 2. Add one line to `table` below: `screen(&frame.<that view>)`.
//!
//! The rest is done here and in the store (`AgentStore`): the window's watch of the workspace it shows, the expiry,
//! newest wins, the vault lock, the slot, the yes that is asked before unsaved work or a saved item the session did not
//! open is touched, and the no. A request never takes the keyboard, closes or replaces nothing and raises no window.

use std::rc::Rc;

use fugue_store::{AgentEvent, AgentRequest, AgentScreen, SlotKind, Split};
use gpui::{App, Context, Entity, Window};

use crate::frame::AppFrame;
use crate::modules::has_view;

const GONE: &str = "This request is no longer waiting.";
const UNREAD: &str = "The request could not be read.";
const UNKNOWN: &str = "This version cannot show what the agent asked for.";

type Show = Box<dyn Fn(AgentRequest, &mut Window, &mut App)>;

/// A registered screen, with the view behind it.
pub(crate) struct Screen {
    id: &'static str,
    kind: SlotKind,
    show: Show,
    holds_unsaved: Box<dyn Fn(&App) -> bool>,
    lock: Box<dyn Fn(&mut App)>,
}

// The line of the first module's screen in `table` is its first caller outside the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn screen<S: AgentScreen>(view: &Entity<S>) -> Rc<Screen> {
    let (shown, held, locked) = (view.clone(), view.clone(), view.clone());
    Rc::new(Screen {
        id: S::ID,
        kind: S::SLOT,
        show: Box::new(move |request, window, cx| shown.update(cx, |view, cx| view.show(request, window, cx))),
        holds_unsaved: Box::new(move |cx| held.read(cx).holds_unsaved(cx)),
        lock: Box::new(move |cx| locked.update(cx, |view, cx| view.lock(cx))),
    })
}

/// The screens an agent can open: one line per screen. No module has one yet, so a watch names none, and the host
/// tells an agent that this app cannot show the screen (rather than that no window is open).
fn table(_frame: &AppFrame) -> Vec<Rc<Screen>> {
    Vec::new()
}

/// What the frame keeps for this.
#[derive(Default)]
pub(crate) struct AgentScreens {
    pub(crate) screens: Vec<Rc<Screen>>,
    /// The screens were told of the lock that stands.
    locked: bool,
}

impl AgentScreens {
    fn of(&self, id: &str) -> Option<Rc<Screen>> {
        self.screens.iter().find(|screen| screen.id == id).cloned()
    }

    fn ids(&self) -> Vec<&'static str> {
        self.screens.iter().filter(|screen| has_view(screen.kind)).map(|screen| screen.id).collect()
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
        self.sync_agent(cx);
    }

    /// After a change of the grid, the store or the lock: the watch follows the workspace the window shows, and a
    /// request that waits for its slot looks again.
    pub(crate) fn sync_agent(&mut self, cx: &mut Context<Self>) {
        let locked = self.gated(cx);
        if locked && !self.agent.locked {
            for screen in &self.agent.screens {
                (screen.lock)(cx);
            }
        }
        self.agent.locked = locked;
        // Behind the gate nothing can be shown, so nothing is watched: the agent is told that no window is open.
        let workspace = if locked { None } else { self.agent_workspace(cx) };
        let ids = self.agent.ids();
        self.window_state.read(cx).agent().clone().update(cx, |requests, cx| {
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

    /// New requests get their slot; then every request whose screen is on screen goes to it, or waits for a yes.
    fn take_requests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gated(cx) {
            return;
        }
        let requests = self.window_state.read(cx).agent().clone();
        for id in requests.update(cx, |requests, _| requests.place()) {
            if let Some(screen) = self.agent.of(&id) {
                self.open_for_agent(screen.kind, window, cx);
            }
        }
        let waiting: Vec<_> = requests.read(cx).waiting().map(|request| (request.request_id.clone(), request.screen.clone())).collect();
        for (request_id, screen) in waiting {
            let Some(screen) = self.agent.of(&screen) else {
                requests.update(cx, |requests, cx| requests.take(&request_id, cx));
                self.warn(UNKNOWN, cx);
                continue;
            };
            // A slot behind a maximized one is not on screen.
            if !self.grid.is_open(screen.kind) || self.grid.maximized().is_some() && self.grid.active_kind() != screen.kind {
                continue;
            }
            // Asked here, after what came before it was shown.
            let unsaved = (screen.holds_unsaved)(cx);
            let request = requests.update(cx, |requests, cx| {
                let waits = requests.waiting().find(|request| request.request_id == request_id)?;
                let saved_item = !waits.draft.is_empty() && !waits.target.is_empty();
                if unsaved || saved_item && !waits.opened_by_session {
                    requests.ask(&request_id, cx);
                    return None;
                }
                requests.take(&request_id, cx)
            });
            if let Some(request) = request {
                (screen.show)(request, window, cx);
            }
        }
    }

    /// Opens the slot of `kind` when it is not there: in an Empty slot, else beside the active one, which stays the
    /// active one and keeps the keyboard. Nothing is replaced or closed, and a maximized slot stays as it is: with no
    /// room the request waits, and runs out if no slot is opened for it.
    fn open_for_agent(&mut self, kind: SlotKind, window: &mut Window, cx: &mut Context<Self>) {
        if !has_view(kind) || self.grid.is_open(kind) || self.grid.maximized().is_some() {
            return;
        }
        let active = self.grid.active();
        let slots = self.grid.slots();
        // Not the Empty slot that holds the keyboard: its buttons would go from under it.
        let free = slots.iter().find(|slot| slot.kind == SlotKind::Empty && !self.slot_holds_focus(slot.id, window, cx));
        let free = free.map(|slot| slot.id);
        if free.is_none() && !self.grid.can_split(active, Split::Right) && !self.grid.can_split(active, Split::Down) {
            return;
        }
        // The grid moves as for a press, so that it is seen where the slot came from.
        self.travel(true, active, window, cx, |this, cx| {
            let target = free.or_else(|| this.grid.split(active, Split::Right)).or_else(|| this.grid.split(active, Split::Down));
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
#[path = "agent_screens_tests.rs"]
mod tests;

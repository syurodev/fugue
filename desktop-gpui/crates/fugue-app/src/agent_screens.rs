//! What an agent asks the app to show, on the frame's side (FUG-514, FUG-515). It serves every module and names none
//! outside the table.
//!
//! To let an agent open screens of a module:
//! 1. Implement `fugue_store::AgentScreen` for the view of the module's slot (the trait says what each method owes).
//!    `show` is handed an `AgentFill`: check the request, set the form to the saved item or empty it, put
//!    `request().draft` into it, keep the fill until a save has succeeded and give it back from `showing`.
//! 2. In the form, draw the mark beside every field the agent filled (`ui_kit::FormField::filled_by_agent` or
//!    `ui_kit::agent_marker`, while `AgentFill::is_agents`), call `AgentFill::edited` when the user changes a value,
//!    and under a secret field draw `ui_kit::secret_note` with the place by the values the form holds now.
//! 3. On Save, Test and Connect, drop each stored secret that `AgentScreen::drops_secret` says; a form that is a child
//!    of the registered view asks `AgentFill::drops_secret` instead.
//! 4. Add one line to `table` below: `screen(&frame.<that view>)`.
//! 5. If the module must do something when its slot is opened, its line is in `slot_opened`, which a press uses too.
//!    It is held to the same: with `read` false it reads nothing that reaches another machine.
//! 6. Run `fugue_store::agent_screen_contract` on the view in a test of the module.
//!
//! `agent_demo.rs` is a made-up module that does all of it.
//!
//! The rest is done here, in `agent_slot.rs` (which slot a request gets), in `agent_notices.rs` (the banner and the
//! question above the slot's body: a module writes nothing for them) and in the store (`AgentStore`): the window's
//! watch of the workspace it shows, the expiry, newest wins, the vault lock, the slot and its workspace, the yes that
//! is asked before unsaved work or a saved item the session did not open is touched, and the no. A request the host
//! pushes never takes the keyboard, closes or replaces nothing and raises no window; one the user pressed for (a card)
//! opens as a press does. With two windows on one workspace, the window whose watch is newest gets what is pushed,
//! which need not be the one in use.

use std::collections::HashMap;
use std::rc::Rc;

use fugue_store::{
    refused_words, AgentEvent, AgentFill, AgentLoad, AgentRequest, AgentScreen, AskReason, FieldValue, SecretState, SlotKind,
};
use gpui::{App, Context, Entity, Subscription, Window};

use crate::agent_demo::DemoForm;
use crate::agent_notices::{who, SlotNotices};
use crate::agent_slot::RoomNotice;
use crate::file_find::in_own_window;
use crate::frame::AppFrame;
use crate::modules::has_view;

const GONE: &str = "This request is no longer waiting.";
const UNREAD: &str = "The request could not be read.";
const UNKNOWN: &str = "This version cannot show what the agent asked for.";

type Show = Box<dyn Fn(AgentFill, &mut Window, &mut App)>;
type Unsaved = Box<dyn Fn(&AgentRequest, &App) -> bool>;
type Saved = Box<dyn Fn(&AgentRequest, &str, &App) -> Option<FieldValue>>;
type Holds = Box<dyn Fn(&str, &App) -> Option<FieldValue>>;
type Secrets = Box<dyn Fn(&AgentRequest, &App) -> Vec<SecretState>>;
type Place = Box<dyn Fn(&AgentRequest, &App) -> bool>;
/// Hands the fill of the page the view holds, if it holds one, to the caller.
type Showing = Box<dyn Fn(&App, &mut dyn FnMut(&AgentFill))>;
type Follow = Box<dyn Fn(&mut Context<AppFrame>) -> Subscription>;
type Lock = Box<dyn Fn(&mut Window, &mut App)>;

/// A registered view, and what it draws.
pub(crate) struct Screen {
    ids: &'static [&'static str],
    pub(crate) kind: SlotKind,
    show: Show,
    holds_unsaved: Unsaved,
    pub(crate) saved: Saved,
    pub(crate) holds: Holds,
    pub(crate) secrets: Secrets,
    pub(crate) place: Place,
    elsewhere: Place,
    pub(crate) showing: Showing,
    lock: Lock,
    /// Calls `forget_unshown` when the view notifies.
    follow: Follow,
}

pub(crate) fn screen<S: AgentScreen>(view: &Entity<S>) -> Rc<Screen> {
    let (shown, held, asked, locked) = (view.clone(), view.clone(), view.clone(), view.clone());
    let (showing, followed) = (view.clone(), view.clone());
    let (holding, secret, placed) = (view.clone(), view.clone(), view.clone());
    let moved = view.clone();
    Rc::new(Screen {
        ids: S::IDS,
        kind: S::SLOT,
        show: Box::new(move |fill, window, cx| shown.update(cx, |view, cx| view.show(fill, window, cx))),
        holds_unsaved: Box::new(move |request, cx| held.read(cx).holds_unsaved(request, cx)),
        saved: Box::new(move |request, field, cx| asked.read(cx).saved(request, field, cx)),
        holds: Box::new(move |field, cx| holding.read(cx).holds(field, cx)),
        secrets: Box::new(move |request, cx| secret.read(cx).secrets(request, cx)),
        place: Box::new(move |request, cx| placed.read(cx).target_is_place(request, cx)),
        elsewhere: Box::new(move |request, cx| moved.read(cx).elsewhere(request, cx)),
        showing: Box::new(move |cx, take| {
            if let Some(fill) = showing.read(cx).showing(cx) {
                take(fill)
            }
        }),
        lock: Box::new(move |window, cx| locked.update(cx, |view, cx| view.lock(window, cx))),
        follow: Box::new(move |cx| {
            cx.observe(&followed, |frame, _, cx| {
                // What is said of its page may have changed with it.
                frame.agent.changed += 1;
                frame.forget_unshown(cx);
            })
        }),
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
    /// The screens are about to be locked: nothing is handed to one until then, or the lock would empty it.
    locking: bool,
    pub(crate) room: RoomNotice,
    /// What stands above the body of each slot that draws it (`agent_notices.rs`).
    pub(crate) notices: HashMap<SlotKind, SlotNotices>,
    /// Counts the notifies of the registered views: the frames are worked out again after one.
    pub(crate) changed: u64,
    /// The made-up module of the demo; `None` outside it.
    pub(crate) demo_form: Option<Entity<DemoForm>>,
}

impl AgentScreens {
    /// The view that draws `id`, when this version draws its slot.
    pub(crate) fn of(&self, id: &str) -> Option<Rc<Screen>> {
        self.screens.iter().find(|screen| has_view(screen.kind) && screen.ids.contains(&id)).cloned()
    }

    fn ids(&self) -> Vec<&'static str> {
        self.screens.iter().filter(|screen| has_view(screen.kind)).flat_map(|screen| screen.ids).copied().collect()
    }
}

impl AppFrame {
    /// Takes one line of the table.
    pub(crate) fn add_screen(&mut self, screen: Rc<Screen>, cx: &mut Context<Self>) {
        (screen.follow)(cx).detach();
        self.agent.screens.push(screen);
    }

    /// Registers the screens and starts following what the window's requests do.
    pub(crate) fn watch_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for screen in table(self) {
            self.add_screen(screen, cx);
        }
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
        self.follow_vault(cx);
        let requests = self.window_state.read(cx).agent().clone();
        // Behind the gate nothing can be shown, and before the first answer about the stored layout the restore may
        // still replace what a request filled. Neither watches: the agent is told that no window is open. A read that
        // failed does not hold the watch back.
        let layout = self.layout.read(cx);
        let waits = self.gated(cx) || !(layout.restore_settled() || layout.read_answered());
        let workspace = if waits { None } else { self.agent_workspace(cx) };
        let ids = self.agent.ids();
        requests.update(cx, |requests, cx| {
            requests.watch(workspace.as_deref(), &ids, cx);
            if requests.waiting().next().is_some() {
                cx.notify();
            }
        });
        self.forget_unshown(cx);
    }

    /// Locks the screens after a change of the vault's state, and drops what was asked before it. A lock, also one that
    /// was opened again before any frame: nothing was handed out before the first status.
    fn follow_vault(&mut self, cx: &mut Context<Self>) {
        let epoch = self.store.read(cx).vault().read(cx).state().epoch();
        if !self.agent.epoch.replace(epoch.clone()).is_some_and(|before| before != epoch && before != Default::default()) {
            return;
        }
        let (screens, frame) = (self.agent.screens.clone(), cx.weak_entity());
        self.agent.locking = true;
        in_own_window(cx, move |window, cx| {
            screens.iter().for_each(|screen| (screen.lock)(window, cx));
            // What the host made since the change goes to its screen only now.
            let _ = frame.update(cx, |frame, cx| {
                frame.agent.locking = false;
                frame.take_requests(window, cx);
            });
        });
        let requests = self.window_state.read(cx).agent().clone();
        requests.update(cx, |requests, cx| requests.vault_changed(cx));
        // Nothing of a request stays drawn, also nothing that was folding away.
        self.agent.notices.clear();
    }

    /// The workspace the window shows: that of the active slot's draft, else of the session the person is on or left
    /// last, else the one in view.
    fn agent_workspace(&self, cx: &Context<Self>) -> Option<String> {
        let window = self.window_state.read(cx);
        let last = window.agent().read(cx).in_view().map(str::to_owned);
        let tree = self.store.read(cx).tree();
        // Before the host's first list, and while the link is down, nothing new is known.
        if !tree.listed() {
            return last;
        }
        let listed = |id: &str| !id.is_empty() && tree.workspaces().iter().any(|ws| ws.id == id);
        let draft = window.draft().filter(|id| self.draft_slot == Some(self.grid.active()) && listed(id));
        if let Some(workspace) = draft {
            return Some(workspace.to_owned());
        }
        let session = self.person_session();
        let own = session.and_then(|session| self.session_workspace(session, cx));
        // A session whose place is not known yet (one that just started) leaves the watch where it was.
        let stays = session.is_some() && last.as_deref().is_some_and(listed);
        own.or_else(|| last.filter(|_| stays)).or_else(|| self.vault_workspace(cx).map(|(id, _)| id))
    }

    /// The saved value of `field` for the request, as its module says it.
    #[cfg(test)]
    pub(crate) fn agent_saved(&self, request: &AgentRequest, field: &str, cx: &App) -> Option<FieldValue> {
        (self.agent.of(&request.screen)?.saved)(request, field, cx)
    }

    /// What `take` makes of the page in the slot of `kind` and of the view that holds it, while the store still knows
    /// its request: what a banner there is about.
    pub(crate) fn agent_shown<T>(&self, kind: SlotKind, cx: &App, take: impl Fn(&Screen, &AgentFill) -> T) -> Option<T> {
        let requests = self.window_state.read(cx).agent().read(cx);
        let mut found = None;
        for screen in self.agent.screens.iter().filter(|screen| screen.kind == kind) {
            (screen.showing)(cx, &mut |fill| {
                if found.is_none() && requests.shown(&fill.request().request_id).is_some() {
                    found = Some(take(screen, fill));
                }
            });
        }
        found
    }

    /// Forgets what screens were given once no view holds it. A closed slot forgets nothing: its view may keep the
    /// page. One that a screen refused after taking it (`AgentFill::refuse`) is forgotten too, and said once.
    pub(crate) fn forget_unshown(&mut self, cx: &mut Context<Self>) {
        let (mut held, mut refused) = (Vec::new(), Vec::new());
        for screen in &self.agent.screens {
            (screen.showing)(cx, &mut |fill| match fill.is_refused() {
                true => refused.push(fill.request().clone()),
                false => held.push(fill.request().request_id.clone()),
            });
        }
        let requests = self.window_state.read(cx).agent().clone();
        // Still known, so not said yet.
        refused.retain(|request| requests.read(cx).shown(&request.request_id).is_some());
        requests.update(cx, |requests, cx| requests.keep_shown(&held, cx));
        for request in refused {
            self.warn(refused_words(&who(&request), !request.draft.is_empty()), cx);
        }
        self.sync_agent_notices(cx);
    }

    /// New requests get their slot; then every request whose screen is on screen goes to it, or waits for a yes.
    fn take_requests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gated(cx) {
            // Nothing waits behind the gate: the next one without room is news again, at most once a minute.
            self.say_room(None, cx);
            return;
        }
        self.follow_vault(cx);
        if self.agent.locking {
            return;
        }
        let requests = self.window_state.read(cx).agent().clone();
        // A module that reads its list for a request does not read again what the user had unfolded.
        let quiet = requests.read(cx).unplaced().next().is_some() || requests.read(cx).waiting().next().is_some();
        self.quiet_modules(quiet, cx);
        // Opening a slot changes the grid, which gives up a stored layout that is still to be restored: only the user
        // does that.
        let layout = self.layout.read(cx);
        let (settled, answered) = (layout.restore_settled(), layout.read_answered());
        let unplaced: Vec<(Rc<AgentRequest>, bool)> =
            requests.read(cx).unplaced().map(|(request, pressed)| (request.clone(), pressed)).collect();
        // Slots made here, whose module has not had its opening step.
        let mut made = Vec::new();
        for (request, pressed) in unplaced {
            // One of a screen this app does not have is said below.
            let Some(kind) = self.agent.of(&request.screen).map(|screen| screen.kind) else { continue };
            let was_open = self.grid.is_open(kind);
            if pressed {
                self.press_for_agent(kind, window, cx);
            } else if settled {
                self.open_for_agent(kind, window, cx);
            }
            // Without a slot it is tried again at each later change of the grid, until it runs out.
            if self.grid.is_open(kind) {
                if !was_open {
                    made.push(kind);
                }
                requests.update(cx, |requests, _| requests.placed(&request.request_id));
            }
        }
        // Those that never had a slot: one whose slot the user closed waits for nothing.
        let homeless: Vec<String> = requests.read(cx).unplaced().map(|(request, _)| request.request_id.clone()).collect();
        let waiting: Vec<_> = requests.read(cx).waiting().map(|(request, agreed, pressed)| (request.clone(), agreed, pressed)).collect();
        let mut without_room = None;
        for (request, agreed, pressed) in waiting {
            let request_id = request.request_id.clone();
            let Some(screen) = self.agent.of(&request.screen) else {
                requests.update(cx, |requests, cx| requests.take(&request_id, cx));
                self.warn(UNKNOWN, cx);
                continue;
            };
            if !self.on_screen(screen.kind) {
                if self.grid.is_open(screen.kind) || homeless.contains(&request_id) {
                    without_room = Some(self.room_words(screen.kind, window, cx));
                }
                continue;
            }
            let read = pressed || request.load == AgentLoad::Auto;
            let place = (screen.place)(&request, cx);
            let saved_item = !place && !request.draft.is_empty() && !request.target.is_empty() && !request.opened_by_session;
            // Asked here, after what came before it was shown.
            let ask = AskReason {
                unsaved: !agreed.unsaved && (screen.holds_unsaved)(&request, cx),
                saved_item: !agreed.saved_item && saved_item,
                // A card the user pressed is their yes to where it is.
                elsewhere: !pressed && !agreed.elsewhere && (screen.elsewhere)(&request, cx),
            };
            if ask.any() {
                // The slot does not move for a question, so that a no leaves it where it was. One made for this request
                // still has its module's own opening, as a press from where the person is would give it.
                if let Some(at) = made.iter().position(|kind| *kind == screen.kind) {
                    made.swap_remove(at);
                    self.move_for_agent(screen.kind, None, read, cx);
                }
                requests.update(cx, |requests, cx| requests.ask(&request_id, ask, cx));
                continue;
            }
            made.retain(|kind| *kind != screen.kind);
            self.move_for_agent(screen.kind, Some(&request.workspace_id), read, cx);
            let taken = requests.update(cx, |requests, cx| {
                let newer = requests.newer(&request_id);
                let taken = requests.take(&request_id, cx)?;
                requests.record_shown(taken.clone(), newer, cx);
                Some(taken)
            });
            if let Some(request) = taken {
                (screen.show)(AgentFill::new(request.clone(), place), window, cx);
                let mut kept = false;
                (screen.showing)(cx, &mut |fill| kept |= fill.request().request_id == request.request_id);
                if !kept {
                    self.warn(refused_words(&who(&request), !request.draft.is_empty()), cx);
                }
            }
        }
        self.forget_unshown(cx);
        self.quiet_modules(false, cx);
        // Until the first answer about the stored layout nothing is said: the restore may still bring the slot.
        if settled || answered || without_room.is_none() {
            self.say_room(without_room, cx);
        }
    }
}

#[cfg(test)]
#[path = "agent_screens_rig.rs"]
pub(crate) mod rig;

#[cfg(test)]
#[path = "agent_screens_slot_tests.rs"]
mod slot_tests;
#[cfg(test)]
#[path = "agent_screens_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "agent_screens_answer_tests.rs"]
mod answer_tests;

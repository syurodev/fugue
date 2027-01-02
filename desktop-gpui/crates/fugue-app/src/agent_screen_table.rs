//! The table of the views an agent can open screens of (FUG-514), and what the frame keeps of each to ask it by. One
//! line per view; the rest is in `agent_screens.rs`.

use std::rc::Rc;

use fugue_store::{AgentFill, AgentRequest, AgentScreen, FieldValue, SecretState, SlotKind};
use gpui::{App, Context, Entity, Subscription, Window};

use crate::frame::AppFrame;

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
    pub(crate) ids: &'static [&'static str],
    pub(crate) kind: SlotKind,
    pub(crate) show: Show,
    pub(crate) holds_unsaved: Unsaved,
    /// See `AgentScreen::elsewhere`.
    pub(crate) elsewhere: Unsaved,
    pub(crate) saved: Saved,
    pub(crate) holds: Holds,
    pub(crate) secrets: Secrets,
    pub(crate) place: Place,
    pub(crate) showing: Showing,
    pub(crate) lock: Lock,
    /// Calls `forget_unshown` when the view notifies.
    pub(crate) follow: Follow,
}

pub(crate) fn screen<S: AgentScreen>(view: &Entity<S>) -> Rc<Screen> {
    let (shown, held, asked, locked) = (view.clone(), view.clone(), view.clone(), view.clone());
    let (showing, followed) = (view.clone(), view.clone());
    let (holding, secret, placed, away) = (view.clone(), view.clone(), view.clone(), view.clone());
    Rc::new(Screen {
        ids: S::IDS,
        kind: S::SLOT,
        show: Box::new(move |fill, window, cx| shown.update(cx, |view, cx| view.show(fill, window, cx))),
        holds_unsaved: Box::new(move |request, cx| held.read(cx).holds_unsaved(request, cx)),
        elsewhere: Box::new(move |request, cx| away.read(cx).elsewhere(request, cx)),
        saved: Box::new(move |request, field, cx| asked.read(cx).saved(request, field, cx)),
        holds: Box::new(move |field, cx| holding.read(cx).holds(field, cx)),
        secrets: Box::new(move |request, cx| secret.read(cx).secrets(request, cx)),
        place: Box::new(move |request, cx| placed.read(cx).target_is_place(request, cx)),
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

/// The views an agent can open screens of: one line per view. A screen that is not here is not named by a watch, and the
/// host tells an agent that this app cannot show it (rather than that no window is open).
pub(crate) fn table(frame: &AppFrame) -> Vec<Rc<Screen>> {
    vec![screen(&frame.database)]
}

//! A module's screens that an agent can open (FUG-514). A module implements this for the view of its slot and adds one
//! line to the app's table (`fugue-app/src/agent_screens.rs`, which says the whole of it).

use std::rc::Rc;

use fugue_hostlink::AgentRequest;
use gpui::{App, Context, SharedString, Window};

use crate::grid_types::SlotKind;

pub trait AgentScreen: 'static + Sized {
    /// The ids in the host's registry of the screens this view draws: what a watch says the window can draw. An id is
    /// one view's alone.
    const IDS: &'static [&'static str];
    /// The slot the screens are drawn in.
    const SLOT: SlotKind;

    /// Opens `request.screen` with the request's target, view, load, draft or result id, in the workspace it names. The
    /// slot is on screen already and shows that workspace. Take no keyboard focus, and save and run nothing. With
    /// `AgentLoad::OnClick`, before the user clicks, read nothing that reaches another machine and do not open the
    /// item. The module's own list may be read from the Fugue host, and what the user already had open may be restored
    /// from it. Every string of `request` is untrusted: plain text, never logged.
    fn show(&mut self, request: Rc<AgentRequest>, window: &mut Window, cx: &mut Context<Self>);

    /// True while showing `request` would write over, or hide, work that is not saved. Nothing is then moved or shown:
    /// the request waits for a yes of the user. It is asked before the slot goes to the request's workspace, so judge
    /// by the request, not by what is in view. A draft an agent filled that the user has not saved counts as unsaved,
    /// as the user's own edits do.
    fn holds_unsaved(&self, request: &AgentRequest, cx: &App) -> bool;

    /// The id of the request whose page the view still holds. The banner that says who asked is for this id only, and
    /// what no view says here is forgotten, so give it from `show` on, also while the slot is closed if the view keeps
    /// the page for when it opens again. A filled form: until it is saved, discarded or replaced. A screen that only
    /// shows things: while it stays on what was asked for, and `None` once the user goes to something else. Notify
    /// when the answer changes.
    fn showing(&self, cx: &App) -> Option<String>;

    /// The saved value of `field` of the item `request` names, as the screen would show it: the old side of a table of
    /// old and new values (FUG-515). `None` where there is none, or the module does not say. Never a secret value.
    fn saved(&self, _request: &AgentRequest, _field: &str, _cx: &App) -> Option<SharedString> {
        None
    }

    /// The vault locked, or changed in a way that may have been a lock: drop every value that came from a request.
    fn lock(&mut self, cx: &mut Context<Self>);
}

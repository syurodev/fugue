//! A module's screens that an agent can open (FUG-514). A module implements this for the view of its slot and adds one
//! line to the app's table (`fugue-app/src/agent_screens.rs`, which says the whole of it).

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
    /// slot is on screen already and shows that workspace. Take no keyboard focus, save and run nothing, and with
    /// `AgentLoad::OnClick` read nothing until the user clicks. Every string of `request` is untrusted: plain text,
    /// never logged.
    fn show(&mut self, request: AgentRequest, window: &mut Window, cx: &mut Context<Self>);

    /// True while showing `request` would write over, or hide, work that is not saved. Nothing is then moved or shown:
    /// the request waits for a yes of the user. A draft an agent filled that the user has not saved counts as unsaved,
    /// as the user's own edits do.
    fn holds_unsaved(&self, request: &AgentRequest, cx: &App) -> bool;

    /// The saved value of `field` of the item `request` names, as the screen would show it: the old side of a table of
    /// old and new values (FUG-515). `None` where there is none, or the module does not say. Never a secret value.
    fn saved(&self, _request: &AgentRequest, _field: &str, _cx: &App) -> Option<SharedString> {
        None
    }

    /// The vault locked, or changed in a way that may have been a lock: drop every value that came from a request.
    fn lock(&mut self, cx: &mut Context<Self>);
}

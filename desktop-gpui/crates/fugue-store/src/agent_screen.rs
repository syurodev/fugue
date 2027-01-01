//! A module's screen that an agent can open (FUG-514). A module implements this for the view of its slot and adds one
//! line to the app's table (`fugue-app/src/agent_screens.rs`, which says the whole of it).

use fugue_hostlink::AgentRequest;
use gpui::{App, Context, Window};

use crate::grid_types::SlotKind;

pub trait AgentScreen: 'static + Sized {
    /// The screen's id in the host's registry: what a watch says the window can draw.
    const ID: &'static str;
    /// The slot the screen is drawn in.
    const SLOT: SlotKind;

    /// Opens the screen with the request's target, view, load, draft or result id, in the workspace it names. The slot
    /// is on screen already. Take no keyboard focus, save and run nothing, and with `AgentLoad::OnClick` read nothing
    /// until the user clicks. Every string of `request` is untrusted: plain text, never logged.
    fn show(&mut self, request: AgentRequest, window: &mut Window, cx: &mut Context<Self>);

    /// True while the screen holds edits that are not saved. Nothing is then put over them: the request waits for a
    /// yes of the user.
    fn holds_unsaved(&self, cx: &App) -> bool;

    /// The vault locked: drop every value that came from a request.
    fn lock(&mut self, cx: &mut Context<Self>);
}

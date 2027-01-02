//! A module's screens that an agent can open (FUG-514). A module implements this for the view of its slot and adds one
//! line to the app's table (`fugue-app/src/agent_screens.rs`, which says the whole of it). What the frame draws of a
//! request, the banner and the question before a draft, needs nothing from the module beyond this (FUG-515); the mark
//! beside a filled field and the note of where a secret goes are the module's to draw (`agent_fill.rs`).
//!
//! What the compiler cannot check. `agent_screen_contract`, run in a module's test, does check these:
//! - `show` refuses before it sets anything, puts the draft over the saved item or an empty form and never over an
//!   earlier draft, and keeps the fill until a save has succeeded; a refusal that comes later leaves no draft in the
//!   form, where the screen of the case waits before it refuses;
//! - `holds` and `saved` answer in one shape, `secrets` lists every secret, and Save drops what the secret rule says,
//!   by the saved record as it is then, and keeps a newly typed one;
//! - `holds_unsaved` says so after a typed secret alone and after a draft, and not for a page that was only opened or
//!   whose save worked;
//! - `AgentFill::edited` is called for the user's changes only, and the view notifies after one;
//! - `lock` empties the inputs and typed secrets.
//!
//! It cannot check these:
//! - the mark beside a filled field and `ui_kit::secret_note` under a secret are drawn;
//! - the view notifies when a child entity or a read changes what `holds`, `secrets`, `saved` or `showing` answer;
//! - Test, Connect and all else that sends a stored secret with the form's values ask `drops_secret` too;
//! - a deciding field that the form itself changes after a fill is told to `AgentFill::derive`;
//! - a screen or a deciding field the module's test leaves out of its `ScreenCase`, and a list as a deciding field;
//! - `saved` answers from the module's newest read: the check writes the record through the case's own hook;
//! - a typed secret beside a change of any deciding field but the first of the case;
//! - with load on click nothing is read before the click, and a late refusal leaves nothing in the form.

use fugue_hostlink::AgentRequest;
use gpui::{App, Context, Window};

use crate::agent_fill::AgentFill;
use crate::agent_value::FieldValue;
use crate::grid_types::SlotKind;

/// One secret field of the form, as it is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SecretState {
    /// A value of it is stored for the item. Say true where that is not known.
    pub stored: bool,
    /// The user has typed a new one into the form.
    pub typed: bool,
}

pub trait AgentScreen: 'static + Sized {
    /// The ids in the host's registry of the screens this view draws: what a watch says the window can draw. An id is
    /// one view's alone.
    const IDS: &'static [&'static str];
    /// The slot the screens are drawn in.
    const SLOT: SlotKind;

    /// Opens `fill.request().screen` with the request's target, view, load, draft or result id, in the workspace it
    /// names, and keeps `fill` for `showing`. The slot is on screen already and shows that workspace. A draft goes
    /// into the form only after the form is set to the saved item as read now, or emptied for a new one: never over an
    /// earlier draft or the user's edits. A screen that has to wait before it can fill (a read) first sets the form to
    /// the saved item, or empties it: until the draft is in, an earlier one would stand under a fill that does not know
    /// its fields, and the secret rule would miss them.
    ///
    /// Check everything before setting anything. To refuse a request (an item that is not there, a value the form
    /// cannot take), keep nothing of it: leave the page and what `showing` gives as they were. The user is then told
    /// that it could not be shown. A refusal that comes later goes through `AgentFill::refuse`.
    ///
    /// Take no keyboard focus, and save and run nothing. With `AgentLoad::OnClick`, before the user clicks, read
    /// nothing that reaches another machine and do not open the item. The module's own list may be read from the Fugue
    /// host, and what the user already had open may be restored from it. Every string of the request is untrusted:
    /// plain text, never logged.
    fn show(&mut self, fill: AgentFill, window: &mut Window, cx: &mut Context<Self>);

    /// What the form holds in `field` now, in the shape it would be saved in (trimmed, in lower case, with the default
    /// port: whatever saving does). `None` where there is no such field, or the item is not in the form yet. Never a
    /// secret value.
    fn holds(&self, field: &str, cx: &App) -> Option<FieldValue>;

    /// The secret fields of the item `request` names, one entry each; empty for a screen without secrets.
    fn secrets(&self, request: &AgentRequest, cx: &App) -> Vec<SecretState>;

    /// True while showing `request` would write over, or hide, work that is not saved. Nothing is then moved or shown:
    /// the request waits for a yes of the user. It is asked before the slot goes to the request's workspace, so judge
    /// by the request, not by what is in view. A draft an agent filled that the user has not saved counts as unsaved,
    /// as the user's own edits do. A typed secret counts as unsaved, also when nothing else was changed.
    fn holds_unsaved(&self, request: &AgentRequest, cx: &App) -> bool;

    /// True while showing `request` would take this view, and what follows it, to another workspace than the one
    /// shown. A request the user did not press then waits for a yes.
    fn elsewhere(&self, _request: &AgentRequest, _cx: &App) -> bool {
        false
    }

    /// The fill of the page the view still holds. The banner that says who asked is for its request, and what no view
    /// says here is forgotten, so give it from `show` on, also while the slot is closed if the view keeps the page for
    /// when it opens again. A filled form: until a save has succeeded, or it is discarded or replaced; a save that
    /// failed keeps it. A screen that only shows things: while it stays on what was asked for, and `None` once the user
    /// goes to something else. A refused fill (`AgentFill::refuse`) is given for as long, until the page shows
    /// something else.
    ///
    /// Notify when this, `holds`, `secrets` or `saved` would answer otherwise, also when the change is in a child
    /// entity (an input) or a read that came back.
    fn showing<'a>(&'a self, cx: &'a App) -> Option<&'a AgentFill>;

    /// The saved value of `field` of the item `request` names, in the shape `holds` gives, from the newest read of the
    /// record: the old side of a table of old and new values, and what a deciding field is compared with. It is asked
    /// before a question too, so judge by the request, not by what is in view. `None` where there is none, or the
    /// module does not know it now: a field that decides where a secret goes then counts as changed. Never a secret
    /// value.
    fn saved(&self, _request: &AgentRequest, _field: &str, _cx: &App) -> Option<FieldValue> {
        None
    }

    /// True where the target of `request` is a place the screen works at (the connection of a console), not an item
    /// that saving the page writes over: a draft then asks only for unsaved work, has no table of changes, and is
    /// checked before it is run. A deciding field in it still drops the secret.
    fn target_is_place(&self, _request: &AgentRequest, _cx: &App) -> bool {
        false
    }

    /// True when a stored secret must be dropped by what is about to use the form (Save, Test, Connect): the fill on
    /// the page changes where it is sent, and `typed`, a new one for it in the form, is false. Ask once for each
    /// secret, and do not write this anew.
    ///
    /// A form that is a child entity of this view cannot ask this while it is being updated (`holds` would read it, and
    /// gpui stops the app): it asks `AgentFill::drops_secret` with its own values.
    fn drops_secret(&self, typed: bool, cx: &App) -> bool {
        self.showing(cx).is_some_and(|fill| {
            let request = fill.request();
            fill.drops_secret(typed, |field| self.holds(field, cx), |field| self.saved(request, field, cx))
        })
    }

    /// The vault locked, or changed in a way that may have been a lock: drop every value that came from a request,
    /// the text in the inputs and typed secrets too.
    fn lock(&mut self, window: &mut Window, cx: &mut Context<Self>);
}

//! The modal dialog shell (FUG-450): one look for a confirm, a type-the-name confirm and a form, over the Kit's
//! `Dialog` (dim layer, focus trap, Escape, focus return, open and close animation that reduced motion skips).
//!
//! The caller gives the words and what a submit does; the shell owns the busy and error state. A submit returns a task:
//! while it runs the buttons are off and Escape does nothing; `Ok` closes the dialog; `Err` keeps it open, with the
//! message under the fields and everything typed kept. The message is shown as is: give words safe to show.
//!
//! One shell dialog per window: `open_dialog` answers `false` and does nothing while any dialog (the Command Palette
//! too) is up, or while the window bars overlays (`bar_overlays`, the vault gate).

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, SharedString, Task, Window};
use gpui_component::dialog::{DialogEntrance, DialogId};
use gpui_component::input::InputState;
use gpui_component::WindowExt as _;

use crate::dialog_rules::{backdrop_closes, enter_submits, name_matches, shown_name, Gate};
use crate::dialog_view::{body, footer};
use crate::overlays;
use crate::theme::{Tokens, RADIUS_PANEL};
use crate::{px, screen_px};

/// The width of the dialog at 100 percent; a small window makes it narrower.
const WIDTH: f32 = 440.0;

type Body = Rc<dyn Fn(bool, &mut Window, &mut App) -> AnyElement>;
type Ask = Rc<dyn Fn(&App) -> bool>;
type Submit = Rc<dyn Fn(&mut Window, &mut App) -> Task<Result<(), SharedString>>>;

/// What a dialog says and holds. Build with `confirm` or `form`.
pub struct DialogSpec {
    pub(crate) title: SharedString,
    pub(crate) action: SharedString,
    pub(crate) message: Option<SharedString>,
    pub(crate) destructive: bool,
    pub(crate) name: Option<SharedString>,
    pub(crate) body: Option<Body>,
    changed: Option<Ask>,
    ready: Option<Ask>,
    composing: Option<Ask>,
}

impl DialogSpec {
    /// A question with two answers. `action` names what happens ("Delete workspace"), never "OK".
    pub fn confirm(title: impl Into<SharedString>, action: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            action: action.into(),
            message: None,
            destructive: false,
            name: None,
            body: None,
            changed: None,
            ready: None,
            composing: None,
        }
    }

    /// A form. `body` draws the fields and is told when a submit is running, to turn them off; it keeps their state.
    pub fn form(
        title: impl Into<SharedString>,
        action: impl Into<SharedString>,
        body: impl Fn(bool, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self { body: Some(Rc::new(body)), ..Self::confirm(title, action) }
    }

    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// The action cannot be taken back: it is drawn in the danger colour and Enter does not run it.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    /// Destructive, and only after `name` is typed. See `dialog_rules.rs` for how names are compared.
    pub fn type_to_confirm(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self.destructive()
    }

    /// Whether the form differs from how it opened: then a click on the dim layer does not close it.
    pub fn changed(mut self, changed: impl Fn(&App) -> bool + 'static) -> Self {
        self.changed = Some(Rc::new(changed));
        self
    }

    /// Whether the form may be sent; the action is off otherwise.
    pub fn ready(mut self, ready: impl Fn(&App) -> bool + 'static) -> Self {
        self.ready = Some(Rc::new(ready));
        self
    }

    /// Whether an input method is composing in one of the form's fields: a submit waits for it to end.
    pub fn composing(mut self, composing: impl Fn(&App) -> bool + 'static) -> Self {
        self.composing = Some(Rc::new(composing));
        self
    }
}

/// The state of an open dialog.
pub(crate) struct Shell {
    pub(crate) spec: DialogSpec,
    pub(crate) busy: bool,
    pub(crate) error: Option<SharedString>,
    pub(crate) typed: Option<Entity<InputState>>,
    dismissed: bool,
    submit: Submit,
    id: Option<DialogId>,
}

impl Shell {
    pub(crate) fn dismiss(&mut self) {
        self.dismissed = true;
    }

    pub(crate) fn gate(&self, cx: &App) -> Gate {
        let typed = self.typed.as_ref().map(|input| input.read(cx));
        let named = match (&self.spec.name, typed) {
            (Some(name), Some(input)) => name_matches(&input.value(), name),
            _ => true,
        };
        Gate {
            busy: self.busy,
            dismissed: self.dismissed,
            composing: typed.is_some_and(|input| input.is_composing()) || self.spec.composing.as_ref().is_some_and(|ask| ask(cx)),
            ready: named && self.spec.ready.as_ref().is_none_or(|ask| ask(cx)),
        }
    }

    fn changed(&self, cx: &App) -> bool {
        self.typed.as_ref().is_some_and(|input| !input.read(cx).value().is_empty()) || self.spec.changed.as_ref().is_some_and(|ask| ask(cx))
    }

    fn finish(&mut self, result: Result<(), SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        if self.dismissed {
            return;
        }
        match result {
            // Stays busy while it leaves, so the buttons do not flash back.
            Ok(()) => {
                if let Some(id) = self.id {
                    window.defer(cx, move |window, cx| window.close_dialog_by_id(id, cx));
                }
            }
            Err(message) => {
                self.busy = false;
                self.error = Some(message);
            }
        }
        cx.notify();
        window.refresh();
    }
}

/// Runs the action, unless the dialog is busy, composing or not ready.
pub(crate) fn submit(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
    if !shell.read(cx).gate(cx).may_submit() {
        return;
    }
    let run = shell.update(cx, |shell, cx| {
        shell.busy = true;
        shell.error = None;
        cx.notify();
        shell.submit.clone()
    });
    window.refresh();
    let task = run(window, cx);
    let shell = shell.downgrade();
    window
        .spawn(cx, async move |cx| {
            let result = task.await;
            cx.update(|window, cx| shell.update(cx, |shell, cx| shell.finish(result, window, cx)).ok()).ok();
        })
        .detach();
}

/// Opens a dialog. `false`: a dialog is already up or overlays are barred, and nothing happened.
pub fn open_dialog(
    spec: DialogSpec,
    on_submit: impl Fn(&mut Window, &mut App) -> Task<Result<(), SharedString>> + 'static,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if overlays::barred(window, cx) || window.has_active_dialog(cx) {
        return false;
    }
    let typed = spec.name.as_ref().map(|name| {
        let label = format!("Type {} to confirm", shown_name(name));
        let input = cx.new(|cx| InputState::new(window, cx));
        (input, SharedString::from(label))
    });
    let label = typed.as_ref().map(|(_, label)| label.clone());
    let typed = typed.map(|(input, _)| input);
    let shell = cx.new(|_| Shell { spec, busy: false, error: None, typed, dismissed: false, submit: Rc::new(on_submit), id: None });
    let held = shell.clone();
    let id = window.open_dialog(cx, move |dialog, window, cx| {
        // Barred or dismissed: nothing of it is painted, not even the dim layer.
        if overlays::barred(window, cx) || shell.read(cx).dismissed {
            return dialog.invisible().overlay(false).close_button(false).entrance(DialogEntrance::None);
        }
        let state = shell.read(cx);
        let border = Tokens::of(cx).border_subtle;
        let (busy, title, enter) = (state.busy, state.spec.title.clone(), enter_submits(state.spec.destructive));
        let dismissable = backdrop_closes(busy, state.changed(cx));
        let (ok, cancel) = (shell.clone(), shell.clone());
        let width = px(WIDTH).min(window.viewport_size().width - screen_px(32.0));
        dialog
            .title(title)
            .close_button(false)
            .w(width)
            .rounded(px(RADIUS_PANEL))
            .border_color(border)
            .entrance(DialogEntrance::FadeSlide)
            .overlay_closable(dismissable)
            // The Kit's Enter. It never closes by itself: a submit closes when its task says so.
            .on_ok(move |_, window, cx| {
                if enter {
                    submit(&ok, window, cx);
                }
                false
            })
            .on_cancel(move |_, _, cx| !cancel.read(cx).busy)
            .child(body(&shell, label.clone(), window, cx))
            .footer(footer(&shell, cx))
    });
    held.update(cx, |shell, _| shell.id = Some(id));
    let shell = held.downgrade();
    let dismiss = move |cx: &mut App| drop(shell.update(cx, |shell, _| shell.dismiss()));
    overlays::hold_dialog(id, Box::new(dismiss), window, cx);
    true
}

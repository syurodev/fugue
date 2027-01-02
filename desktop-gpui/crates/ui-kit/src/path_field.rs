//! A form field for a path (FUG-452): a label, a text field that can be typed in, and a native "Choose file…" or
//! "Choose folder…" button, with optional help, warning and error lines. Every path field of a form is one.
//!
//! The value is only text for the form. The client does not read, stat or expand it; the host does. Which
//! characters in it are hidden or deceptive is the host's to say: the form passes the host's display text to
//! `set_warning`. The value is never logged.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{div, Context, Entity, EventEmitter, FontWeight, SharedString, Subscription, Window};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use crate::controls::{button, text_input, ButtonKind, ControlSize};
use crate::dialogs::{pick_paths, Dialog, PickKind, PickOptions};
use crate::field_note::agent_marker;
use crate::form::field_error;
use crate::px;
use crate::theme::Tokens;
use crate::widgets::{lucide, ICON_SM};

const DIALOG_FAILED: &str = "The file dialog could not be opened. You can type the path.";
const NOT_TEXT: &str = "The chosen path has characters this field cannot hold. Choose another, or type the path.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathFieldEvent {
    /// The user changed the value: typed, pasted or chose it. `set_value` does not send this.
    Changed,
    /// Enter in the text field.
    Submitted,
}

/// What a dialog's answer does to the field.
#[derive(PartialEq, Eq)]
enum Outcome {
    Set(String),
    Keep,
    Say(&'static str),
}

/// A path the field would change (not UTF-8, or a control character such as a line break, which a one-line field
/// rewrites) is refused, never altered.
fn outcome(dialog: Dialog<Vec<PathBuf>>) -> Outcome {
    match dialog {
        Dialog::Chosen(paths) => match paths.first().and_then(|p| p.to_str()).filter(|p| !p.chars().any(char::is_control)) {
            Some(path) => Outcome::Set(path.to_owned()),
            None => Outcome::Say(NOT_TEXT),
        },
        Dialog::Cancelled => Outcome::Keep,
        Dialog::Failed => Outcome::Say(DIALOG_FAILED),
    }
}

pub struct PathField {
    input: Entity<InputState>,
    kind: PickKind,
    label: SharedString,
    help: Option<SharedString>,
    error: Option<SharedString>,
    warning: Option<SharedString>,
    notice: Option<&'static str>,
    disabled: bool,
    /// The value is still the one an agent put there.
    filled: bool,
    /// A dialog of this field is open: no second one.
    choosing: bool,
    /// Counts `set_value`, so an answer for an earlier value of the form is dropped.
    generation: u64,
    _typed: Subscription,
}

impl EventEmitter<PathFieldEvent> for PathField {}

impl PathField {
    pub fn new(kind: PickKind, label: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = match kind {
            PickKind::File => "/path/to/file",
            PickKind::Folder => "/path/to/folder",
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let typed = cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.edited(cx),
            InputEvent::PressEnter { .. } => cx.emit(PathFieldEvent::Submitted),
            _ => {}
        });
        Self {
            input,
            kind,
            label: label.into(),
            help: None,
            error: None,
            warning: None,
            notice: None,
            disabled: false,
            filled: false,
            choosing: false,
            generation: 0,
            _typed: typed,
        }
    }

    /// A line under the field that is always there.
    pub fn help(mut self, text: impl Into<SharedString>) -> Self {
        self.help = Some(text.into());
        self
    }

    /// The value as it stands, untrimmed.
    pub fn value(&self, cx: &gpui::App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// The form sets the value (a stored record, a reset). Any warning and the answer of an open dialog are
    /// dropped. A one-line field turns line breaks into spaces.
    pub fn set_value(&mut self, value: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        self.notice = None;
        self.warning = None;
        let value: SharedString = value.into();
        self.input.update(cx, |input, cx| input.set_value(value, window, cx));
        cx.notify();
    }

    /// The form's own error, until it sets `None`.
    pub fn set_error(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        self.error = error;
        cx.notify();
    }

    /// The host's words about the current value, such as its display text for hidden characters. It goes away
    /// when the value changes.
    pub fn set_warning(&mut self, warning: Option<SharedString>, cx: &mut Context<Self>) {
        self.warning = warning;
        cx.notify();
    }

    /// Puts the agent's mark beside the label while `filled`, as `FormField::filled_by_agent` does.
    pub fn set_filled(&mut self, filled: bool, cx: &mut Context<Self>) {
        self.filled = filled;
        cx.notify();
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        self.disabled = disabled;
        cx.notify();
    }

    pub fn is_composing(&self, cx: &gpui::App) -> bool {
        self.input.read(cx).is_composing()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        self.warning = None;
        cx.emit(PathFieldEvent::Changed);
        cx.notify();
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.choosing {
            return;
        }
        self.choosing = true;
        self.notice = None;
        let generation = self.generation;
        let answer = pick_paths(PickOptions { kind: self.kind, ..Default::default() }, cx);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |field, window, cx| field.answered(generation, answer, window, cx)).ok();
        })
        .detach();
        cx.notify();
    }

    fn answered(&mut self, generation: u64, answer: Dialog<Vec<PathBuf>>, window: &mut Window, cx: &mut Context<Self>) {
        self.choosing = false;
        cx.notify();
        if self.disabled || generation != self.generation {
            return;
        }
        match outcome(answer) {
            Outcome::Set(path) => {
                self.input.update(cx, |input, cx| input.set_value(path, window, cx));
                self.edited(cx);
            }
            Outcome::Say(notice) => self.notice = Some(notice),
            Outcome::Keep => {}
        }
    }
}

impl Render for PathField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (fg, muted, danger, warning_fg) = (t.fg, t.fg_muted, t.tone_danger.fg, t.tone_warning.fg);
        let choose = match self.kind {
            PickKind::File => "Choose file…",
            PickKind::Folder => "Choose folder…",
        };
        let line = |text: SharedString, colour| div().w_full().min_w_0().text_size(px(12.0)).text_color(colour).child(text);
        let warning = self.warning.clone().map(|text| {
            h_flex()
                .w_full()
                .gap_1()
                .items_start()
                .child(lucide(Lucide::TriangleAlert, ICON_SM, cx).text_color(warning_fg))
                .child(line(text, warning_fg).flex_1())
        });
        let pick = button(("path-field-choose", cx.entity_id()), choose, ButtonKind::Secondary, ControlSize::Default)
            .accessibility_label(format!("{}: {choose}", self.label))
            .disabled(self.disabled || self.choosing)
            .on_click(cx.listener(|this, _, window, cx| this.choose(window, cx)));
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_x_2()
                    .items_center()
                    .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child(self.label.clone()))
                    .children(self.filled.then(|| agent_marker(("path-field-mark", cx.entity_id()), cx))),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(text_input(&self.input, ControlSize::Default).aria_label(self.label.clone()).disabled(self.disabled)),
                    )
                    .child(div().flex_shrink_0().child(pick)),
            )
            .children(self.help.clone().map(|text| line(text, muted)))
            .children(warning)
            .children(self.notice.map(|text| line(text.into(), danger)))
            .children(self.error.clone().map(|text| field_error(text, cx)))
    }
}

#[cfg(test)]
#[path = "path_field_tests.rs"]
mod tests;

//! The control scale: one height, radius, padding and text size per control size, and the helpers that
//! apply them to the Kit's inputs, buttons and selects.
//!
//! Purpose: modules never size a control by hand; they pick `Default` or `Compact` and a kind.
//! Owner: the Kit layer (FUG-401).
//! Callers: `fugue-module-session`, `fugue-module-accounts`, `fugue-app`.

use gpui::prelude::*;
use gpui::{div, App, ClickEvent, ElementId, Pixels, SharedString, Window};
use gpui_component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::h_flex;
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use gpui_component::searchable_list::{SearchableListDelegate, SearchableListItem};
use gpui_component::select::{Select, SelectState};
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, Size};
use gpui_kit_assets::IconName as Lucide;

use crate::rows::{running_dot, ACTION_REST_OPACITY};
use crate::state_change::{chevron_slot, presence, Press, SwapIcon};
use crate::theme::{Tokens, RADIUS_CONTROL, ROW_BUTTON};
use crate::widgets::{lucide, ICON_MD, ICON_SM};
use crate::{px, screen_px};
use gpui::Entity;

/// Height of a `Default` control: inputs, buttons, selects, search.
pub const CONTROL_H: f32 = 36.0;
/// Height of a `Compact` control: the sidebar filter, toolbars, inline row actions.
pub const CONTROL_H_COMPACT: f32 = 30.0;

/// The two sizes of the scale. `Default` is the answer unless the control sits in a dense place (the sidebar's
/// New session and filter, toolbars, inline row actions). Never mix sizes in one stacked or side-by-side group:
/// controls that sit together share a size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ControlSize {
    #[default]
    Default,
    Compact,
}

impl ControlSize {
    pub fn height(self) -> f32 {
        match self {
            Self::Default => CONTROL_H,
            Self::Compact => CONTROL_H_COMPACT,
        }
    }

    pub fn padding_x(self) -> f32 {
        match self {
            Self::Default => 12.0,
            Self::Compact => 10.0,
        }
    }

    /// The text size that is drawn: inputs, textareas, selects and button labels all use it.
    pub fn text_size(self) -> f32 {
        match self {
            Self::Default => 13.0,
            Self::Compact => 12.0,
        }
    }

    fn icon(self) -> f32 {
        ICON_MD
    }
}

/// What a button is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Ghost,
    /// A secondary action that keeps its outline: a wider grant next to a primary one.
    Bordered,
    Danger,
}

fn kind(button: Button, kind: ButtonKind) -> Button {
    match kind {
        ButtonKind::Primary => button.primary(),
        ButtonKind::Secondary => button.secondary(),
        ButtonKind::Ghost => button.ghost(),
        ButtonKind::Bordered => button.secondary().outline(),
        ButtonKind::Danger => button.danger(),
    }
}

/// A text button. The Kit draws a label in its own size (it ignores a size set on the button), so the label
/// is a child that carries the scale's text size. Add `.icon(..)` and `.on_click(..)`.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, k: ButtonKind, size: ControlSize) -> Button {
    let label: SharedString = label.into();
    kind(Button::new(id), k)
        .h(px(size.height()))
        .px(px(size.padding_x()))
        .rounded(px(RADIUS_CONTROL))
        .accessibility_label(label.clone())
        .child(div().text_size(px(size.text_size())).child(label))
}

/// A quiet text button that opens and closes what is under it: the chevron before its words turns with the state, so
/// that it reads as a control at rest. A screen reader is told whether it is open. Add `.on_click(..)`; `press` is the
/// last one, which the chevron turns from.
pub fn disclosure_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    open: bool,
    press: Option<Press>,
    size: ControlSize,
) -> Button {
    let label: SharedString = label.into();
    let words = h_flex().gap_1().items_center().child(chevron_slot(open, press));
    let words = words.child(div().text_size(px(size.text_size())).child(label.clone()));
    let button = kind(Button::new(id), ButtonKind::Ghost).h(px(size.height())).px(px(size.padding_x())).rounded(px(RADIUS_CONTROL));
    button.accessibility_label(label).aria_expanded(open).child(words)
}

/// A button with a small leading icon and its label ("Stop", "Steer"): the icon follows the kind's text colour, and
/// is muted on a ghost button. That muted colour is the icon's own, so a ghost button that can be disabled has to
/// set `button_glyph` as its icon instead (see the composer chips).
pub fn labeled_icon_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    k: ButtonKind,
    name: Lucide,
    size: ControlSize,
    cx: &App,
) -> Button {
    let glyph: Icon = if k == ButtonKind::Ghost { lucide(name, ICON_SM, cx) } else { Icon::new(name).with_size(Size::Size(px(ICON_SM))) };
    button(id, label, k, size).icon(glyph)
}

/// A button that floats over a list of rows: a press on it stops there, and the wheel still scrolls the rows. Without
/// this the row under the pointer takes the same press.
pub fn over_rows(button: Button) -> Button {
    button.block_mouse_except_scroll()
}

/// The Kit's round "Jump to latest" button over a transcript: with a dot, and words for it, while work goes on below
/// what the reader sees. The dot fades in and out once and is still in between, so it asks for no frames.
pub fn jump_to_latest(running: bool, cx: &App) -> impl FnOnce(Button) -> Button + 'static {
    let mark = running_dot(cx).debug_selector(|| "running-below".into());
    move |button| {
        // A child makes the Kit lay the button out as one with a label: the size of the icon button is set again.
        let button = over_rows(button).size_8().p_0();
        let button = if running { button.tooltip("Jump to latest (still running)") } else { button };
        button
            .child(div().absolute().top(px(3.0)).right(px(3.0)).child(presence("jump-running", running, mark)))
            .child(div().absolute().size_full().debug_selector(|| "jump-to-latest".into()))
    }
}

/// A square icon-only button of the control height. The icon has no colour of its own, so it follows the button:
/// dimmed while disabled, and replaced by the spinner while loading.
pub fn icon_button(
    id: impl Into<ElementId>,
    k: ButtonKind,
    name: Lucide,
    label: impl Into<SharedString>,
    size: ControlSize,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    square_button(id.into(), k, label.into(), size, cx, on_click).icon(Icon::new(name).with_size(Size::Size(px(size.icon()))))
}

/// A small ghost icon button for the end of a list row (`ROW_BUTTON`, the small icon). The caller gives the tooltip,
/// which may say why it is off.
pub fn row_icon_button(
    id: impl Into<ElementId>,
    name: Lucide,
    label: impl Into<SharedString>,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let side = px(ROW_BUTTON);
    let button = muted_ghost(Button::new(id.into()), cx).w(side).h(side).rounded(px(RADIUS_CONTROL));
    button.accessibility_label(label.into()).icon(Icon::new(name).with_size(Size::Size(px(ICON_SM)))).on_click(on_click)
}

/// `row_icon_button` for a thing that is on or off: its name stays, the fill says it is on, and a screen reader is
/// told which it is.
pub fn toggle_icon_button(
    id: impl Into<ElementId>,
    name: Lucide,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let label: SharedString = label.into();
    row_icon_button(id, name, label.clone(), cx, on_click).tooltip(label).selected(on).toggled(on)
}

/// The copy button of the header over a code block or a tool's output (FUG-716): as small as a row's (`ROW_BUTTON`),
/// dimmed at rest, full while `group` is hovered or it has the keyboard, and a check while `copied`. It says `label` in
/// its tooltip and to a screen reader.
pub fn header_copy_button(
    id: impl Into<ElementId>,
    copied: bool,
    label: impl Into<SharedString>,
    group: SharedString,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let id: ElementId = id.into();
    let label: SharedString = label.into();
    let swap = ElementId::from(SharedString::from(format!("swap:{id}")));
    let icon = SwapIcon { id: swap, from: Lucide::Copy, to: Lucide::Check, swapped: copied, size: ICON_SM };
    let side = px(ROW_BUTTON);
    let button = muted_ghost(Button::new(id), cx).w(side).h(side).rounded(px(RADIUS_CONTROL));
    // With a child in it the Kit takes it for a button with words and pads it.
    let button = button.accessibility_label(label.clone()).tooltip(label).on_click(on_click).px_0().child(icon);
    button.opacity(if copied { 1.0 } else { ACTION_REST_OPACITY }).group_hover(group, |s| s.opacity(1.0)).focus_visible(|s| s.opacity(1.0))
}

/// `icon_button` that shows `from`, or `to` while `swapped`; the two cross-fade (FUG-637).
pub fn swap_icon_button(
    id: impl Into<ElementId>,
    k: ButtonKind,
    (from, to, swapped): (Lucide, Lucide, bool),
    label: impl Into<SharedString>,
    size: ControlSize,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let id: ElementId = id.into();
    let icon = SwapIcon { id: ElementId::from(SharedString::from(format!("swap:{id}"))), from, to, swapped, size: size.icon() };
    // With a child in it the Kit takes it for a button with words and pads it, which would cut the icon at both sides.
    square_button(id, k, label.into(), size, cx, on_click).px_0().child(icon)
}

/// The square button both are, without its icon.
fn square_button(
    id: ElementId,
    k: ButtonKind,
    label: SharedString,
    size: ControlSize,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let side = px(size.height());
    let button = Button::new(id);
    let button = if k == ButtonKind::Ghost { muted_ghost(button, cx) } else { kind(button, k) };
    button.w(side).h(side).rounded(px(RADIUS_CONTROL)).accessibility_label(label.clone()).tooltip(label).on_click(on_click)
}

/// The Kit's ghost button with a muted foreground. The Kit's ghost variant has no slot for that colour, so this is a
/// custom variant: hover repeats the ghost's wash, while press and an open menu are a little stronger than the
/// ghost's (`secondary_active`, not `button_active`).
fn muted_ghost(button: Button, cx: &App) -> Button {
    let theme = cx.theme();
    let hover = if theme.mode.is_dark() { theme.accent.opacity(0.5) } else { theme.accent };
    // `active` is both the press and an open menu's trigger.
    let style = ButtonCustomVariant::new(cx).foreground(Tokens::of(cx).icon_muted).hover(hover).active(theme.secondary_active);
    button.custom(style)
}

/// A check box with a label, in the scale's text size. `on_change` gets the new state.
pub fn checkbox(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    size: ControlSize,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Checkbox {
    let label: SharedString = label.into();
    Checkbox::new(id)
        .checked(checked)
        .accessibility_label(label.clone())
        .child(div().text_size(px(size.text_size())).child(label))
        .on_click(move |checked, window, cx| on_change(*checked, window, cx))
}

/// The checkbox's mark alone, for a row that takes the press itself and says what it is: no focus of its own, no
/// name, no click.
pub fn check_mark(id: impl Into<ElementId>, checked: bool, disabled: bool) -> Checkbox {
    let mark = Checkbox::new(id).checked(checked).disabled(disabled).tab_stop(false).role(gpui_base::RoleOverride::Presentational);
    // The Kit keeps the focus off the mark for the left button only: any other press gave it the keyboard, and the
    // list around it lost its keys.
    mark.on_any_mouse_down(|_, window, _| window.prevent_default())
}

/// An on/off switch with an accessible name; `on_change` gets the requested state.
pub fn switch(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Switch {
    Switch::new(id).checked(checked).accessibility_label(label).on_change(move |checked, window, cx| on_change(*checked, window, cx))
}

/// A single-line text field.
pub fn text_input(state: &Entity<InputState>, size: ControlSize) -> Input {
    let input = Input::new(state);
    Styled::text_size(
        Styled::rounded(Styled::px(Styled::h(input, px(size.height())), px(size.padding_x())), px(RADIUS_CONTROL)),
        px(size.text_size()),
    )
}

/// A text field with a leading magnifier.
pub fn search_input(state: &Entity<InputState>, size: ControlSize, cx: &App) -> Input {
    text_input(state, size).prefix(lucide(Lucide::Search, size.icon(), cx))
}

/// A multi-line field: the scale's text size, no fixed height (it grows with its rows).
pub fn textarea(state: &Entity<TextareaState>, size: ControlSize) -> Textarea {
    Styled::text_size(Textarea::new(state), px(size.text_size()))
}

/// The Kit's own side padding inside a multi-line field's text area, which a style cannot change and which does not
/// zoom with the rest.
const TEXTAREA_INSET: f32 = 10.0;

/// `textarea` for a form, among one-line fields: its text starts where theirs does.
pub fn form_textarea(state: &Entity<TextareaState>, size: ControlSize) -> Textarea {
    Styled::px(textarea(state, size), beside_inset(px(size.padding_x())))
}

/// What is left of a field's side padding beside the text area's own inset. At a small scale the inset alone is
/// wider than the padding: nothing is left then, never less.
fn beside_inset(padding: Pixels) -> Pixels {
    (padding - screen_px(TEXTAREA_INSET)).max(screen_px(0.0))
}

/// A drop-down of the given items.
pub fn select<D>(state: &Entity<SelectState<D>>, size: ControlSize) -> Select<D>
where
    D: SearchableListDelegate + 'static,
    <D::Item as SearchableListItem>::Value: PartialEq + Clone,
{
    let select = Styled::px(Styled::h(Select::new(state), px(size.height())), px(size.padding_x()));
    Styled::text_size(Styled::rounded(select, px(RADIUS_CONTROL)), px(size.text_size()))
}

#[cfg(test)]
#[path = "controls_toggle_tests.rs"]
mod toggle_tests;

#[cfg(test)]
mod inset_tests {
    use super::*;

    #[test]
    fn a_text_area_is_never_padded_below_nothing() {
        assert_eq!(beside_inset(screen_px(9.6)), screen_px(0.0));
        assert_eq!(beside_inset(screen_px(15.0)), screen_px(5.0));
    }
}

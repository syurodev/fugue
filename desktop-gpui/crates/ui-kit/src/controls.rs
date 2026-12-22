//! The control scale: one height, radius, padding and text size per control size, and the helpers that
//! apply them to the Kit's inputs, buttons and selects.
//!
//! Purpose: modules never size a control by hand; they pick `Default` or `Compact` and a kind.
//! Owner: the Kit layer (FUG-401).
//! Callers: `fugue-module-session`, `fugue-module-accounts`, `fugue-app`.

use gpui::prelude::*;
use gpui::{div, px, App, ClickEvent, ElementId, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use gpui_component::searchable_list::{SearchableListDelegate, SearchableListItem};
use gpui_component::select::{Select, SelectState};
use gpui_component::switch::Switch;
use gpui_component::{Icon, Sizable as _, Size};
use gpui_kit_assets::IconName as Lucide;

use crate::theme::{Tokens, RADIUS_CONTROL};
use crate::widgets::{lucide, ICON_MD, ICON_SM};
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
    shell(id, label.clone(), k, size).child(div().text_size(px(size.text_size())).child(label))
}

/// A text button before its content: the kind, the scale's box and the accessible name.
fn shell(id: impl Into<ElementId>, name: SharedString, k: ButtonKind, size: ControlSize) -> Button {
    kind(Button::new(id), k).h(px(size.height())).px(px(size.padding_x())).rounded(px(RADIUS_CONTROL)).accessibility_label(name)
}

/// The icon of a ghost button: muted while the button is usable, and the button's own colour otherwise. An icon
/// with a colour of its own (`lucide`) ignores the Kit's disabled style, so a disabled button would look usable.
#[derive(IntoElement)]
pub struct GhostGlyph {
    name: Lucide,
    size: Size,
}

impl GhostGlyph {
    pub fn new(name: Lucide, size: Size) -> Self {
        Self { name, size }
    }
}

impl RenderOnce for GhostGlyph {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::of(cx);
        let inherited = window.text_style().color;
        // A usable ghost button writes in `fg`; any other colour is a state of the Kit's (disabled) and is kept.
        let color = if inherited == t.fg { t.icon_muted } else { inherited };
        Icon::new(self.name).with_size(self.size).text_color(color)
    }
}

/// A button with a small leading icon and its label ("Stop", "Steer"): the icon follows the kind's text colour.
pub fn labeled_icon_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    k: ButtonKind,
    name: Lucide,
    size: ControlSize,
    _cx: &App,
) -> Button {
    if k != ButtonKind::Ghost {
        return button(id, label, k, size).icon(Icon::new(name).with_size(Size::Size(px(ICON_SM))));
    }
    // `.icon(..)` takes only an `Icon`, so the glyph goes in as the first child, at the size the Kit gives an icon.
    let label: SharedString = label.into();
    shell(id, label.clone(), k, size).child(GhostGlyph::new(name, Size::Medium)).child(div().text_size(px(size.text_size())).child(label))
}

/// A square icon-only button of the control height.
pub fn icon_button(
    id: impl Into<ElementId>,
    k: ButtonKind,
    name: Lucide,
    label: impl Into<SharedString>,
    size: ControlSize,
    _cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let side = px(size.height());
    let label: SharedString = label.into();
    let button = kind(Button::new(id), k);
    let button = if k == ButtonKind::Ghost {
        button.p_0().child(GhostGlyph::new(name, Size::Medium))
    } else {
        button.icon(Icon::new(name).with_size(Size::Size(px(ICON_MD))))
    };
    button.w(side).h(side).rounded(px(RADIUS_CONTROL)).accessibility_label(label.clone()).tooltip(label).on_click(on_click)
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

/// A drop-down of the given items.
pub fn select<D>(state: &Entity<SelectState<D>>, size: ControlSize) -> Select<D>
where
    D: SearchableListDelegate + 'static,
    <D::Item as SearchableListItem>::Value: PartialEq + Clone,
{
    Styled::text_size(Styled::rounded(Styled::h(Select::new(state), px(size.height())), px(RADIUS_CONTROL)), px(size.text_size()))
}

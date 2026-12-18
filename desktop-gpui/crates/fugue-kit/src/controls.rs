//! The control scale: one height, radius, padding and text size per control size, and the helpers that
//! apply them to the Kit's inputs, buttons and selects.
//!
//! Purpose: modules never size a control by hand; they pick `Default` or `Compact` and a kind.
//! Owner: the Kit layer (FUG-401).
//! Callers: `fugue-module-session`, `fugue-module-accounts`, `fugue-app`.

use gpui::prelude::*;
use gpui::{px, App, ClickEvent, ElementId, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputState};
use gpui_component::searchable_list::{SearchableListDelegate, SearchableListItem};
use gpui_component::select::{Select, SelectState};
use gpui_component::{Icon, Sizable as _, Size};
use gpui_kit_assets::IconName as Lucide;

use crate::theme::RADIUS_CONTROL;
use crate::widgets::{lucide, ICON_MD, ICON_SM};
use gpui::Entity;

/// Height of a `Default` control: inputs, buttons, selects, search.
pub const CONTROL_H: f32 = 36.0;
/// Height of a `Compact` control: the sidebar filter, toolbars, inline row actions.
pub const CONTROL_H_COMPACT: f32 = 30.0;

/// The two sizes of the scale. `Default` is the answer unless the control sits in a dense place.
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

    pub fn text_size(self) -> f32 {
        match self {
            Self::Default => 13.0,
            Self::Compact => 12.0,
        }
    }

    fn icon(self) -> f32 {
        match self {
            Self::Default => ICON_MD,
            Self::Compact => ICON_SM,
        }
    }
}

/// What a button is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

fn kind(button: Button, kind: ButtonKind) -> Button {
    match kind {
        ButtonKind::Primary => button.primary(),
        ButtonKind::Secondary => button.secondary(),
        ButtonKind::Ghost => button.ghost(),
        ButtonKind::Danger => button.danger(),
    }
}

/// A text button: add `.label(..)` or `.icon(..)` and `.on_click(..)`.
pub fn button(id: impl Into<ElementId>, k: ButtonKind, size: ControlSize) -> Button {
    kind(Button::new(id), k).h(px(size.height())).px(px(size.padding_x())).text_size(px(size.text_size())).rounded(px(RADIUS_CONTROL))
}

/// A square icon-only button of the control height.
pub fn icon_button(
    id: impl Into<ElementId>,
    k: ButtonKind,
    name: Lucide,
    label: &'static str,
    size: ControlSize,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let side = px(size.height());
    let glyph: Icon =
        if k == ButtonKind::Ghost { lucide(name, size.icon(), cx) } else { Icon::new(name).with_size(Size::Size(px(size.icon()))) };
    kind(Button::new(id), k).icon(glyph).w(side).h(side).rounded(px(RADIUS_CONTROL)).tooltip(label).on_click(on_click)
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

/// A drop-down of the given items.
pub fn select<D>(state: &Entity<SelectState<D>>, size: ControlSize) -> Select<D>
where
    D: SearchableListDelegate + 'static,
    <D::Item as SearchableListItem>::Value: PartialEq + Clone,
{
    Styled::text_size(Styled::rounded(Styled::h(Select::new(state), px(size.height())), px(RADIUS_CONTROL)), px(size.text_size()))
}

/// The corner radius of something nested in a rounded surface: the surface's radius minus the gap, never
/// sharper than a control. A control in a 12 px card with 16 px padding gets `RADIUS_CONTROL`.
pub fn concentric(outer: f32, inset: f32) -> f32 {
    (outer - inset).max(RADIUS_CONTROL)
}

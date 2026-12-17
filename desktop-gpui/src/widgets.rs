//! Small shared builders, so the frame modules read like the Electron components they mirror.

use gpui::{px, App, ClickEvent, ElementId, Styled as _, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{Icon, Sizable as _, Size};
use gpui_kit_assets::IconName as Lucide;

use crate::theme::Tokens;

/// `--icon-sm`, `--icon-md` from tokens.css.
pub const ICON_SM: f32 = 14.0;
pub const ICON_MD: f32 = 16.0;

pub fn lucide(name: Lucide, size: f32, cx: &App) -> Icon {
    Icon::new(name).with_size(Size::Size(px(size))).text_color(Tokens::of(cx).icon_muted)
}

/// A ghost icon button with the Electron `IconButton` metrics: 24px (`xs`) or 28px (`sm`).
pub fn icon_button(
    id: impl Into<ElementId>,
    name: Lucide,
    label: &'static str,
    icon_size: f32,
    box_size: f32,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id).ghost().icon(lucide(name, icon_size, cx)).w(px(box_size)).h(px(box_size)).tooltip(label).on_click(on_click)
}

pub fn no_click(_: &ClickEvent, _: &mut Window, _: &mut App) {}

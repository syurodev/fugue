//! The composer's compact controls (FUG-606): the sizes of the one-row box and of the quiet row under it, its ghost
//! and primary buttons, the chips of the lower row and a row of the "+" menu. Nothing here has a border or a shadow: a
//! fill alone separates, and hover, the open state and the focus ring say what can be pressed.

use gpui::prelude::*;
use gpui::{div, App, ElementId, SharedString};
use gpui_component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_component::{h_flex, Disableable as _, Icon, Sizable as _, Size};
use gpui_kit_assets::IconName as Lucide;

use crate::px;
use crate::theme::{Tokens, RADIUS_CONTROL, RADIUS_ISLAND, ROW_H, TEXT_BODY, TEXT_CAPTION};
use crate::widgets::{button_glyph, ICON_MD, ICON_SM};

/// The inset of the box, and the side of the buttons in it: one line makes the box `2 * PAD + BUTTON` high.
pub const COMPOSER_PAD: f32 = 8.0;
pub const COMPOSER_BUTTON: f32 = 32.0;
/// The box's corner. The buttons' radius is this less the inset, so the two are concentric.
pub const RADIUS_COMPOSER: f32 = RADIUS_ISLAND;
/// A chip of the row under the box, and the space above that row.
pub const COMPOSER_CHIP_H: f32 = 28.0;
pub const COMPOSER_BELOW_GAP: f32 = 4.0;
/// The height the row under the box adds to the composer.
pub const COMPOSER_BELOW_H: f32 = COMPOSER_BELOW_GAP + COMPOSER_CHIP_H;

const _: () = assert!(RADIUS_COMPOSER - COMPOSER_PAD == RADIUS_CONTROL);

/// A chip of the row under the box: the caller adds its icon, words and tooltip. `open` keeps it lit while what it
/// opened is out.
pub fn quiet_chip(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool, cx: &App) -> Button {
    let t = Tokens::of(cx);
    Button::new(id)
        .ghost()
        .h(px(COMPOSER_CHIP_H))
        .min_w(px(COMPOSER_CHIP_H))
        .px(px(6.0))
        .rounded(px(RADIUS_CONTROL))
        .accessibility_label(label)
        .when(open, |el| el.bg(t.composer_hover))
}

/// A square ghost button in the box, with a muted icon. `open` keeps it lit.
pub fn composer_button(
    id: impl Into<ElementId>,
    icon: Lucide,
    label: impl Into<SharedString>,
    enabled: bool,
    open: bool,
    cx: &App,
) -> Button {
    let t = Tokens::of(cx);
    Button::new(id)
        .ghost()
        .w(px(COMPOSER_BUTTON))
        .h(px(COMPOSER_BUTTON))
        .flex_shrink_0()
        .rounded(px(RADIUS_CONTROL))
        .accessibility_label(label)
        .disabled(!enabled)
        .when(open, |el| el.bg(t.composer_hover))
        .child(button_glyph(icon, ICON_MD, enabled, cx))
}

/// The button that is what Enter does: a square of the foreground colour whose face cross-fades (every face is drawn,
/// at its own opacity). `off` greys it.
pub fn composer_primary(
    id: impl Into<ElementId>,
    faces: &[(Lucide, f32)],
    label: impl Into<SharedString>,
    off: bool,
    lit: f32,
    cx: &App,
) -> Button {
    let t = Tokens::of(cx);
    // `lit` cross-fades the fill from the off face to the live one.
    let (fill, ink) = (t.composer_hover.blend(t.fg.opacity(lit)), t.fg_muted.blend(t.canvas_bg.opacity(lit)));
    let style = ButtonCustomVariant::new(cx).foreground(ink).hover(fill.opacity(0.9)).active(fill.opacity(0.8));
    let glyphs = faces
        .iter()
        .filter(|(_, alpha)| *alpha > 0.0)
        .map(|(name, alpha)| div().absolute().top_0().left_0().opacity(*alpha).child(Icon::new(*name).with_size(Size::Size(px(ICON_MD)))));
    Button::new(id)
        .custom(style)
        .w(px(COMPOSER_BUTTON))
        .h(px(COMPOSER_BUTTON))
        .flex_shrink_0()
        .rounded(px(RADIUS_CONTROL))
        .bg(fill)
        .text_color(ink)
        .accessibility_label(label)
        .disabled(off)
        .child(div().relative().size(px(ICON_MD)).children(glyphs))
}

/// The mark that starts a row of the "+" menu: an icon, or the sign the row types (Lucide has no bare slash).
#[derive(Clone, Copy, Debug)]
pub enum ActionMark {
    Icon(Lucide),
    Sign(&'static str),
}

/// A row of the composer's "+" menu: its mark, its words and the key that does the same. A button, so it takes Tab,
/// Enter and Space; `cursor` washes the row the arrows stand on.
pub fn action_row(
    id: impl Into<ElementId>,
    mark: ActionMark,
    label: impl Into<SharedString>,
    key: impl Into<SharedString>,
    cursor: bool,
    enabled: bool,
    cx: &App,
) -> Button {
    let t = Tokens::of(cx);
    let (label, key): (SharedString, SharedString) = (label.into(), key.into());
    let face = h_flex()
        .w_full()
        .gap_2()
        .items_center()
        .text_size(px(TEXT_BODY))
        .text_color(if enabled { t.fg } else { t.fg_subtle })
        .child(div().w(px(ICON_SM)).flex_shrink_0().flex().justify_center().map(|slot| match mark {
            ActionMark::Icon(icon) => slot.child(button_glyph(icon, ICON_SM, enabled, cx)),
            ActionMark::Sign(sign) => slot.text_color(if enabled { t.icon_muted } else { t.fg_subtle }).child(sign),
        }))
        .child(div().flex_1().min_w_0().truncate().child(label.clone()))
        .when(!key.is_empty(), |el| el.child(div().text_size(px(TEXT_CAPTION)).text_color(t.fg_muted).child(key)));
    Button::new(id)
        .ghost()
        .w_full()
        .h(px(ROW_H))
        .flex_shrink_0()
        .px_2()
        .rounded(px(RADIUS_CONTROL))
        .accessibility_label(label)
        .disabled(!enabled)
        .when(cursor, |el| el.bg(t.fill_soft))
        .child(face)
}

//! The composer's compact controls (FUG-606): the sizes of the one-row box and of the quiet row under it, its ghost
//! and primary buttons, and the chips of the lower row. Nothing here has a border or a shadow: a
//! fill alone separates, and hover, the open state and the focus ring say what can be pressed.

use gpui::prelude::*;
use gpui::{div, App, ElementId, Hsla, SharedString};
use gpui_component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size};
use gpui_kit_assets::IconName as Lucide;

use crate::px;
use crate::theme::{Tokens, RADIUS_CONTROL, RADIUS_ISLAND};
use crate::widgets::{button_glyph, ICON_MD};

/// The inset of the box, and the side of the buttons in it: one line makes the box `2 * PAD + BUTTON` high.
pub const COMPOSER_PAD: f32 = 8.0;
pub const COMPOSER_BUTTON: f32 = 32.0;
/// The box's corner. The buttons' radius is this less the inset, so the two are concentric.
pub const RADIUS_COMPOSER: f32 = RADIUS_ISLAND;
/// A chip of the row under the box, and the space above that row.
pub const COMPOSER_CHIP_H: f32 = 28.0;
/// The room between the quiet row and the bottom of the slot of a docked composer: the row's chips carry their own air.
pub const COMPOSER_DOCK_PAD: f32 = 6.0;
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

/// What a `quiet_chip` under the pointer is filled with, over the canvas: the Kit's ghost hover, which is half the accent
/// wash in the dark theme. For whatever on a chip has to be painted in the colour behind it.
pub fn quiet_chip_hover(cx: &App) -> Hsla {
    let theme = cx.theme();
    let wash = if theme.mode.is_dark() { theme.accent.opacity(0.5) } else { theme.accent };
    Tokens::of(cx).canvas_bg.blend(wash)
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

//! Small shared builders, so the frame modules read like the Electron components they mirror.

use gpui::prelude::*;
use gpui::{div, relative, App, ClickEvent, Div, ElementId, Hsla, SharedString, Window};
use gpui_component::progress::Progress;
use gpui_component::progress::ProgressCircle;
use gpui_component::spinner::Spinner;
use gpui_component::tag::Tag;
use gpui_component::{h_flex, v_flex, Icon, Sizable as _, Size};
use gpui_kit_assets::IconName as Lucide;

use crate::px;
use crate::theme::{Tokens, RADIUS_CARD, RADIUS_ISLAND};

/// `--icon-sm`, `--icon-md` from tokens.css.
pub const ICON_SM: f32 = 14.0;
pub const ICON_MD: f32 = 16.0;

pub fn lucide(name: Lucide, size: f32, cx: &App) -> Icon {
    Icon::new(name).with_size(Size::Size(px(size))).text_color(Tokens::of(cx).icon_muted)
}

/// The icon of a ghost button that can be disabled: `lucide` while usable, and with no colour of its own while off,
/// because a coloured icon ignores the Kit's disabled style.
pub fn button_glyph(name: Lucide, size: f32, enabled: bool, cx: &App) -> Icon {
    if enabled {
        lucide(name, size, cx)
    } else {
        Icon::new(name).with_size(Size::Size(px(size)))
    }
}

/// The Kit's spinner at a design size. It turns by itself and stands still under reduced motion, so build it only
/// while something is in progress.
pub fn spinner(size: f32, color: Hsla) -> Spinner {
    Spinner::new().with_size(Size::Size(px(size))).color(color)
}

pub fn no_click(_: &ClickEvent, _: &mut Window, _: &mut App) {}

/// The shared island surface: `rounded-xl border border-border-subtle bg-canvas-bg`.
pub fn island(cx: &App) -> Div {
    let t = Tokens::of(cx);
    v_flex().h_full().min_h_0().overflow_hidden().rounded(px(RADIUS_ISLAND)).border_1().border_color(t.border_subtle).bg(t.canvas_bg)
}

/// A small rounded label: a count or an environment badge, tinted by the caller's tone.
pub fn pill(label: impl Into<SharedString>, bg: Hsla, fg: Hsla, cx: &App) -> Tag {
    pill_of(label.into(), bg, fg, cx)
}

/// `pill` around something else than a whole word: one that may be cut, or an icon.
pub fn pill_of(child: impl IntoElement, bg: Hsla, fg: Hsla, cx: &App) -> Tag {
    Tag::custom(bg, fg, Tokens::of(cx).pill_border).rounded_full().xsmall().px(px(6.0)).text_size(px(11.0)).child(child)
}

/// A card inside a slot: `rounded-xl border border-border-subtle bg-surface-base p-4`.
pub fn panel_card(cx: &App) -> Div {
    let t = Tokens::of(cx);
    v_flex().w_full().gap_3().p_4().rounded(px(RADIUS_CARD)).border_1().border_color(t.border_subtle).bg(t.surface_base)
}

/// A horizontal gauge: `value` in [0, 1] filled with `color`, and an optional tick at `marker` (a limit the
/// value is measured against, 0 for none). The Kit's `Progress` draws the bar; the tick is a thin overlay.
pub fn gauge(id: impl Into<ElementId>, value: f64, marker: f64, color: Hsla, label: impl Into<SharedString>, cx: &App) -> Div {
    let tick = Tokens::of(cx).fg_subtle;
    let bar = Progress::new(id).value((value.clamp(0.0, 1.0) * 100.0) as f32).color(color).accessibility_label(label).w_full();
    let row = div().relative().w_full().h(px(8.0)).child(bar);
    if marker > 0.0 && marker < 1.0 {
        row.child(div().absolute().top(px(-2.0)).h(px(12.0)).w(px(2.0)).left(relative(marker as f32)).rounded_full().bg(tick))
    } else {
        row
    }
}

/// A pill with a small leading icon, for a status that is a check mark as much as a word.
pub fn pill_with_icon(label: impl Into<SharedString>, icon: Lucide, bg: Hsla, fg: Hsla, cx: &App) -> Tag {
    let glyph = Icon::new(icon).with_size(Size::Size(px(10.0))).text_color(fg);
    Tag::custom(bg, fg, Tokens::of(cx).pill_border)
        .rounded_full()
        .xsmall()
        .px(px(6.0))
        .text_size(px(11.0))
        .child(h_flex().gap(px(3.0)).items_center().child(glyph).child(label.into()))
}

/// A small progress ring: `value` in [0, 100] filled with `color`.
pub fn ring(id: impl Into<ElementId>, value: f32, color: Hsla, label: impl Into<SharedString>) -> ProgressCircle {
    ProgressCircle::new(id).value(value.clamp(0.0, 100.0)).color(color).accessibility_label(label).with_size(Size::Size(px(ICON_SM)))
}

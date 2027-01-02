//! `Banner::quiet` (FUG-732): the banner on the surface of the app's other cards, for one that stands over a form for
//! as long as the form does. Only its icon has the tone's colour. The first line holds the words and, at the trailing
//! end, the actions: long words wrap beside them, and the actions go under only where the words would be left narrower
//! than `WORDS_MIN`.
//!
//! Owner: the Kit layer. Callers: `banner.rs`.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, FontWeight};
use gpui_component::{h_flex, v_flex};

use super::{Banner, BannerAction};
use crate::controls::{button, row_icon_button, ButtonKind, ControlSize, CONTROL_H_COMPACT};
use crate::px;
use crate::theme::{Tokens, RADIUS_CARD, TEXT_BODY};
use crate::widgets::{lucide, ICON_MD};
use gpui_kit_assets::IconName as Lucide;

/// A line of the banner's words, which its icon is centred on.
const LINE: f32 = 20.0;
/// From the top edge to the middle of the first line, with or without a button on it.
const PAD: f32 = 12.0;
/// What the words keep beside the actions.
const WORDS_MIN: f32 = 220.0;
/// Between the words and what is under them.
const UNDER: f32 = 4.0;

pub(super) fn draw(banner: Banner, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let (fg, surface, edge, mark) = (t.fg, t.surface_base, t.border_subtle, banner.tone.tone(t).fg);
    let icon = lucide(banner.icon.unwrap_or_else(|| banner.tone.default_icon()), ICON_MD, cx).text_color(mark);
    let inert = banner.inert;
    let action = banner.action.map(|action| {
        let BannerAction { id, label, on_click } = action;
        let button = button(id, label, ButtonKind::Ghost, ControlSize::Compact).tab_stop(!inert);
        button.when(!inert, |el| el.on_click(move |event, window, cx| on_click(event, window, cx))).into_any_element()
    });
    let dismiss = banner.dismiss.map(|dismiss| {
        let on_click = dismiss.on_click;
        let button = row_icon_button(dismiss.id, Lucide::X, dismiss.label.clone(), cx, move |event, window, cx| {
            if !inert {
                on_click(event, window, cx)
            }
        });
        button.tooltip(dismiss.label).tab_stop(!inert).into_any_element()
    });
    let actions: Vec<AnyElement> = action.into_iter().chain(banner.trailing).chain(dismiss).collect();
    // A button is taller than a line: the words and the icon are set down to its middle, and the block up.
    let set = if actions.is_empty() { 0.0 } else { (CONTROL_H_COMPACT - LINE) / 2.0 };
    let words = v_flex()
        .flex_grow(1.0)
        .flex_basis(px(WORDS_MIN))
        .min_w_0()
        .py(px(set))
        .text_size(px(TEXT_BODY))
        .line_height(px(LINE))
        .text_color(fg);
    let words = words
        .children(banner.title.map(|title| div().font_weight(FontWeight::MEDIUM).child(title)))
        .when(!banner.message.is_empty(), |el| el.child(banner.message));
    let actions = (!actions.is_empty()).then(|| h_flex().ml_auto().flex_shrink_0().items_center().gap_1().mr(px(-4.0)).children(actions));
    let head = h_flex().w_full().min_w_0().flex_wrap().items_center().gap_x_3().child(words).children(actions);
    let tall = banner.body.is_some();
    let icon = h_flex().h(px(LINE)).mt(px(set)).flex_shrink_0().items_center().child(icon);
    let column = v_flex().flex_1().min_w_0().child(head).children(banner.body.map(|body| {
        // A first line with a button on it already has room under its words.
        div().w_full().min_w_0().pt(px((UNDER - set).max(0.0))).child(body)
    }));
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap_3()
        .px_4()
        .pt(px(PAD - set))
        .pb(px(if tall { PAD } else { PAD - set }))
        .rounded(px(RADIUS_CARD))
        .border_1()
        .border_color(edge)
        .bg(surface)
        .child(icon)
        .child(column)
        .into_any_element()
}

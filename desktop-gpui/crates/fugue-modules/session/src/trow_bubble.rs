//! The fill of a user's bubble (FUG-684). A message that waits to be taken is drawn quieter, at a weaker fill with a
//! hairline, and fades to the normal bubble when it is taken. The hairline lies over the bubble, so neither state
//! changes its size. With reduced motion there is no fade, and nothing here loops.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Div, ElementId, SharedString};

use ui_kit::{fade_in, fade_time, px, settle_fill, Tokens, RADIUS_MD};

use crate::trow::Ctx;

/// The share of the normal fill a waiting bubble has.
const QUIET: f32 = 0.5;

fn hairline(t: &Tokens) -> Div {
    div().absolute().inset_0().rounded(px(RADIUS_MD)).border_1().border_color(t.border_subtle)
}

pub(crate) fn filled(bubble: Div, item_id: &str, waits: bool, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let fill = t.fill_soft;
    if waits {
        return bubble.relative().bg(fill.opacity(QUIET)).child(hairline(t)).into_any_element();
    }
    let bubble = bubble.bg(fill);
    if !ctx.model.taken_fade(item_id, cx.reduce_motion()) {
        return bubble.into_any_element();
    }
    let id = |name: &str| ElementId::from(SharedString::from(format!("{name}:{item_id}")));
    let time = fade_time(cx);
    let leaving = fade_in(hairline(t), id("taken-line"), time, |t| 1.0 - t);
    settle_fill(bubble.relative().child(leaving), id("taken"), fill, QUIET, time)
}

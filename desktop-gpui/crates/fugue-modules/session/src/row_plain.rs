//! The fallback row: one muted line for an item the mapping has no richer row for.

use gpui::prelude::*;
use gpui::{div, App, IntoElement, SharedString};

use ui_kit::px;
use ui_kit::{plain_text, Tokens};

pub fn render(id: u64, text: &SharedString, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    div()
        .w_full()
        .min_w_0()
        .px_2()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(t.fg_subtle)
        .child(plain_text(("plain-text", id), text.clone()))
}

//! A user message: a right-aligned soft bubble, as in the Electron transcript.

use gpui::prelude::*;
use gpui::{div, relative, App, IntoElement, SharedString};

use ui_kit::px;
use ui_kit::{plain_text, Tokens, RADIUS_MD};

pub fn render(id: u64, text: &SharedString, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    div().w_full().flex().justify_end().child(
        div()
            .max_w(relative(0.8))
            .px_3()
            .py(px(8.0))
            .rounded(px(RADIUS_MD))
            .bg(t.fill_soft)
            .text_size(px(13.0))
            .line_height(px(19.0))
            .text_color(t.fg)
            .child(plain_text(("user-text", id), text.clone())),
    )
}

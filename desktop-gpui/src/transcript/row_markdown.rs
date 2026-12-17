//! Assistant text and fenced code: the Kit `TextView` parses the Markdown on a background task, caches
//! the parse in element state keyed by item id, and highlights fences with tree-sitter.

use gpui::prelude::*;
use gpui::{div, px, App, ElementId, IntoElement, SharedString};
use gpui_component::text::TextView;

use crate::theme::Tokens;

pub fn render(id: impl Into<ElementId>, source: &SharedString, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    div().w_full().min_w_0().text_size(px(13.0)).line_height(px(20.0)).text_color(t.fg).child(TextView::markdown(id, source.clone()))
}

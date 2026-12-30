//! What a view can only know from the layout or the fonts: how wide it was laid out, and how wide a line of text is.

use gpui::prelude::*;
use gpui::{canvas, font, App, Bounds, FontWeight, Pixels, SharedString, TextRun, Window};
use gpui_component::ActiveTheme as _;

use crate::{px, scale, TEXT_SM};

/// Draws nothing: it hands `seen` the width its parent was laid out with, which a render only knows a frame late. When
/// `seen` says it needs one, one more frame is drawn.
pub fn watch_width(seen: impl Fn(Pixels, &mut App) -> bool + 'static) -> impl IntoElement {
    let measure = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        if seen(bounds.size.width, cx) {
            window.request_animation_frame();
        }
    };
    canvas(measure, |_, _, _, _| {}).absolute().inset_0()
}

/// The width of `text` on one line of small interface type, in design pixels.
pub fn small_text_width(text: &str, weight: FontWeight, window: &Window, cx: &App) -> f32 {
    let line = SharedString::from(text.replace(['\n', '\r'], " "));
    let mut face = font(cx.theme().font_family.clone());
    face.weight = weight;
    let run =
        TextRun { len: line.len(), font: face, color: cx.theme().foreground, background_color: None, underline: None, strikethrough: None };
    window.text_system().shape_line(line, px(TEXT_SM), &[run], None).width.as_f32() / scale()
}

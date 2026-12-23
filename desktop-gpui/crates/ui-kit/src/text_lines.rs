//! How many lines a sentence takes, known before it is laid out: a panel that opens at its final height needs it
//! (FUG-578).

use gpui::{font, App, Hsla, TextRun, Window};
use gpui_component::ActiveTheme as _;

use crate::scale::px;

/// The lines `text` wraps to in the theme's font at `size`, in a box `width` wide (both in design units). None for an
/// empty text.
pub fn wrapped_lines(text: &str, size: f32, width: f32, window: &Window, cx: &App) -> usize {
    if text.is_empty() {
        return 0;
    }
    let run = TextRun {
        len: text.len(),
        font: font(cx.theme().font_family.clone()),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window.text_system().shape_text(text.to_owned().into(), px(size), &[run], Some(px(width)), None);
    shaped.map_or(1, |lines| lines.iter().map(|line| line.wrap_boundaries().len() + 1).sum())
}

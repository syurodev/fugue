//! The marks of deleted places over the gutter of the code view (FUG-496): one small red line
//! between two line numbers, which opens and closes the old lines.
//!
//! Owner: the code module (FUG-496). Callers: the views of the file, once wired.

use gpui::prelude::*;
use gpui::{div, App, IntoElement, SharedString};
use ui_kit::{deleted_line, deleted_place, px, screen_px, DELETED_HIT_H};

/// Where the gutter's digits are, in the view's own pixels.
#[derive(Clone, Copy)]
pub(crate) struct Digits {
    pub left: f32,
    pub width: f32,
    pub view_height: f32,
}

/// The mark of the change that began at `old_start_line`, at `boundary` of the view: the top of the
/// line the old ones stood before, or the end of the last.
pub(crate) fn deleted_mark(
    old_start_line: u32,
    open: bool,
    boundary: f32,
    digits: Digits,
    on_press: impl Fn(&mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let label = if open { "Hide removed lines" } else { "Show removed lines" };
    let id = SharedString::from(format!("code-deleted:{old_start_line}"));
    let (top, inset) = deleted_place(boundary, digits.view_height, f32::from(px(DELETED_HIT_H)), f32::from(px(2.0)));
    let line = deleted_line(id, label, digits.width, inset, on_press, cx);
    div().absolute().left(screen_px(digits.left)).top(screen_px(top)).child(line)
}

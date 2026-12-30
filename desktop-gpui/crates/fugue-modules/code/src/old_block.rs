//! The old lines of a deleted place, drawn over the blank rows the editor makes for them, or in
//! place in the reading view (FUG-496): a red bar, a `-` in the gutter, and Copy.
//!
//! Owner: the code module (FUG-496). Callers: the views of the file, once wired.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, SharedString};
use gpui_component::ActiveTheme as _;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{copy_text, px, row_icon_button, screen_px, Tokens, RADIUS_SM};

use crate::unfold::Shown;

/// The width of the red bar at the left.
const BAR_W: f32 = 3.0;
/// How far the text slides down as it comes in.
const SLIDE: f32 = 6.0;

/// `shown` as it stands this frame: `row_height` and `gutter_w` are the view's own, so that the old
/// lines start level with the new. `old_text` is what Copy takes, all of it.
pub(crate) fn old_block(shown: &Shown, row_height: f32, gutter_w: f32, old_text: SharedString, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let row = |line: &SharedString| {
        let sign = div().w(screen_px(gutter_w)).flex_shrink_0().flex().justify_center().text_color(t.status_danger).child("-");
        let text = div().flex_1().min_w_0().whitespace_nowrap().overflow_hidden().child(line.clone());
        div().h(screen_px(row_height)).flex().items_center().child(sign).child(text)
    };
    let rows = shown.block.lines.iter().take(shown.rows as usize).map(row);
    let text = div().relative().top(px(-SLIDE * (1.0 - shown.alpha))).opacity(shown.alpha).children(rows);
    let id = SharedString::from(format!("code-old-copy:{}", shown.old_start_line));
    let label = if shown.block.cut { "Copy the removed lines (only part of them was sent)" } else { "Copy the removed lines" };
    let copy = row_icon_button(id, Lucide::Copy, label, cx, move |_, _, cx| copy_text(old_text.to_string(), cx));
    div()
        .relative()
        .w_full()
        .h(screen_px(row_height * shown.rows as f32))
        .overflow_hidden()
        .rounded(px(RADIUS_SM))
        .bg(t.tone_danger.bg)
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(cx.theme().mono_font_size)
        .child(text)
        .child(div().absolute().left_0().top_0().bottom_0().w(px(BAR_W)).bg(t.status_danger))
        .child(div().absolute().right_1().top_0().opacity(shown.alpha).child(copy))
        .into_any_element()
}

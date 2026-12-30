//! The old lines of a deleted place in the code view (FUG-496), drawn over the blank rows the
//! editor makes for them: a red bar, a `-` under each line number, the old text where the code is,
//! and Copy.
//!
//! Owner: the code module (FUG-496). Callers: `marks`.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, SharedString};
use gpui_component::ActiveTheme as _;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{copy_text, px, row_icon_button, screen_px, BlockAt, Tokens};

use crate::unfold::Shown;

/// The width of the red bar.
const BAR_W: f32 = 3.0;
/// How far the text slides down as it comes in.
const SLIDE: f32 = 6.0;

/// `shown` as it stands this frame, laid out as `at` says; only the rows in view are built.
/// `old_text` is what Copy takes.
pub(crate) fn old_block(shown: &Shown, at: &BlockAt, old_text: SharedString, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let height = at.row_height * shown.rows as f32;
    let rows = (at.from..at.to.min(shown.rows)).filter_map(|row| Some((row, shown.block.lines.get(row as usize)?)));
    let drawn = rows.map(|(row, line)| {
        let sign = div().absolute().left_0().w(screen_px(at.number_right)).flex().justify_end().text_color(t.status_danger).child("-");
        let text = div().absolute().left(screen_px(at.text_left - at.gutter)).whitespace_nowrap().child(line.clone());
        // The old text is cut off where the text area starts, as the code is when scrolled sideways.
        let text =
            div().absolute().left(screen_px(at.gutter)).right_0().h_full().overflow_hidden().child(text.h_full().flex().items_center());
        let slot = div().absolute().left_0().right_0().top(screen_px(at.row_height * row as f32)).h(screen_px(at.row_height));
        slot.child(sign.h_full().items_center()).child(text)
    });
    let text = div().relative().size_full().top(px(-SLIDE * (1.0 - shown.alpha))).opacity(shown.alpha).children(drawn);
    let id = SharedString::from(format!("code-old-copy:{}", shown.old_start_line));
    let label = if shown.block.cut { "Copy the removed lines (only part of them was sent)" } else { "Copy the removed lines" };
    let copy = row_icon_button(id, Lucide::Copy, label, cx, move |_, _, cx| copy_text(old_text.to_string(), cx));
    let bar = div().absolute().left(screen_px(at.bar_left)).top(px(1.0)).h(screen_px((height - 2.0).max(0.0)));
    div()
        .relative()
        .w(screen_px(at.width))
        .h(screen_px(height))
        .overflow_hidden()
        .block_mouse_except_scroll()
        .text_color(t.fg_muted)
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(cx.theme().mono_font_size)
        .child(text)
        .child(bar.w(px(BAR_W)).rounded_full().bg(t.status_danger))
        .child(div().absolute().right_3().top_0().opacity(shown.alpha).child(copy))
        .into_any_element()
}

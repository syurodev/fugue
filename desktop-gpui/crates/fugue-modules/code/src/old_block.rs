//! The old lines of a deleted place in the code view (FUG-496), drawn over the blank rows the
//! editor makes for them: a red bar, a `-` under each line number, the old text where the code is,
//! and Copy.
//!
//! Owner: the code module (FUG-496). Callers: `marks`.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Div, SharedString};
use gpui_component::ActiveTheme as _;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{copy_text, h_scroll, px, row_icon_button, screen_px, BlockAt, Tokens};

use crate::unfold::Shown;

/// The width of the red bar.
const BAR_W: f32 = 3.0;
/// How far the text slides down as it comes in.
const SLIDE: f32 = 6.0;
/// The room after a line, so that its end comes out from under the Copy button.
const AFTER: f32 = 40.0;

/// One old line, never wrapped.
pub(crate) fn old_row(line: SharedString) -> Div {
    let row = div().flex_none().flex().items_center().pr(px(AFTER)).whitespace_nowrap();
    let name = line.clone();
    let text = name.clone();
    let text = div().debug_selector(move || format!("old-text:{text}")).child(line);
    row.debug_selector(move || format!("old-row:{name}")).child(text)
}

/// `shown` as it stands this frame, laid out as `at` says; only the rows in view are built.
/// `old_text` is what Copy takes.
pub(crate) fn old_block(shown: &Shown, at: &BlockAt, old_text: SharedString, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let height = at.row_height * shown.rows as f32;
    let rows = (at.from..at.to.min(shown.rows)).filter_map(|row| Some((row, shown.block.lines.get(row as usize)?)));
    let (mut signs, mut texts) = (Vec::new(), Vec::new());
    for (row, line) in rows {
        let sign = div().absolute().left_0().w(screen_px(at.number_right)).flex().justify_end().text_color(t.status_danger).child("-");
        let slot = sign.top(screen_px(at.row_height * row as f32)).h(screen_px(at.row_height));
        signs.push(slot.items_center());
        texts.push(old_row(line.clone()).h(screen_px(at.row_height)));
    }
    // The old lines start where the code does and scroll sideways with it. A line longer than any
    // of the file is reached by scrolling the block further. No scrollbar: the block is whole rows
    // and it would cross the last one.
    let widest = shown.block.lines.iter().max_by_key(|line| line.chars().count()).cloned().unwrap_or_default();
    let moved = div().flex().flex_col().ml(screen_px(at.text_left - at.gutter)).pt(screen_px(at.row_height * at.from as f32));
    let moved = moved.children(texts).child(old_row(widest).h(screen_px(0.0)).invisible());
    let id = SharedString::from(format!("code-old-scroll:{}", shown.old_start_line));
    let area = div().absolute().left(screen_px(at.gutter)).right_0().top_0().child(h_scroll(id, moved).bare());
    let text = div().relative().size_full().top(px(-SLIDE * (1.0 - shown.alpha))).opacity(shown.alpha).child(area).children(signs);
    let id = SharedString::from(format!("code-old-copy:{}", shown.old_start_line));
    let label = if shown.block.cut { "Copy the removed lines (only part of them was sent)" } else { "Copy the removed lines" };
    let copy = row_icon_button(id, Lucide::Copy, label, cx, move |_, _, cx| copy_text(old_text.to_string(), cx));
    let bar = div().absolute().left(screen_px(at.bar_left)).top(px(1.0)).h(screen_px((height - 2.0).max(0.0)));
    div()
        .debug_selector(|| "old-block".into())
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

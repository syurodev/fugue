//! What is drawn of the host's words about a running turn (FUG-711): "Requesting…" where the first row of the turn will
//! come, so the app does not look stopped, and the thinking tokens beside a thought's title, in tabular digits so it
//! does not shiver as it grows.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, SharedString};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as Lucide;

use ui_kit::px;
use ui_kit::{icon_slot, tabular_figures, working_text, Tokens, COLUMN, GAP_QUIET, LINE_QUIET, TEXT_SM};

/// The thinking tokens beside a thought's title: secondary text in tabular digits.
pub fn tokens(text: &str, cx: &App) -> AnyElement {
    div()
        .debug_selector(|| "thought-tokens".into())
        .flex_shrink_0()
        .text_size(px(TEXT_SM))
        .font_features(tabular_figures())
        .text_color(Tokens::of(cx).fg_muted)
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

/// The words that wait for the first row, as tall as a row's line and with its gap above, so the row that takes their
/// place does not move a thought or a work group; prose has a message's gap and steps down to it. A sweep crosses them now and then while the agent works (FUG-706).
pub fn words(label: &str, sweep: Option<u64>, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let text = div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(TEXT_SM))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(t.fg_muted)
        .child(working_text("turn-words-shimmer", label.to_owned(), sweep));
    let row = h_flex().min_h(px(LINE_QUIET)).px_1().gap_2().items_center().child(icon_slot(Lucide::Brain, true, cx)).child(text);
    div()
        .debug_selector(|| "turn-words".into())
        .w_full()
        .pt(px(GAP_QUIET))
        .flex()
        .justify_center()
        .child(div().w_full().max_w(px(COLUMN)).child(row))
        .into_any_element()
}

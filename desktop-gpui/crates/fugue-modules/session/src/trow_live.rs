//! The live line of a running turn (FUG-559): the host's "Requesting…" and its thinking tokens, under the last row. The
//! words are the host's (`ComposerSession`); this only draws them, in the quiet line's own type, with the token count in
//! tabular digits so it does not shiver as it grows. A sweep crosses the label now and then while the agent works (FUG-706); the token
//! count stays still.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, SharedString};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as Lucide;

use fugue_store::LiveTurn;
use ui_kit::px;
use ui_kit::{icon_slot, pressable, tabular_figures, working_text, Tokens, COLUMN, GUTTER, LINE_QUIET, TEXT_SM};

/// The thinking tokens beside a thought's title: secondary text in tabular digits.
pub fn tokens(text: &str, cx: &App) -> AnyElement {
    div()
        .flex_shrink_0()
        .text_size(px(TEXT_SM))
        .font_features(tabular_figures())
        .text_color(Tokens::of(cx).fg_muted)
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

/// The line at the tail of the transcript, in the column the rows use.
pub fn line(turn: &LiveTurn, sweep: Option<u64>, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let label = (!turn.label.is_empty()).then(|| {
        div()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(TEXT_SM))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(t.fg_muted)
            .child(working_text("live-turn-shimmer", turn.label.clone(), sweep))
    });
    let counted = (!turn.tokens.is_empty()).then(|| tokens(&turn.tokens, cx));
    let row = h_flex()
        .min_h(px(LINE_QUIET))
        .px_1()
        .gap_2()
        .items_center()
        .child(icon_slot(Lucide::Brain, true, cx))
        .children(label)
        .children(counted);
    div()
        .id("live-turn")
        .flex_shrink_0()
        .px(px(GUTTER))
        .pb_2()
        .flex()
        .justify_center()
        .child(div().w_full().max_w(px(COLUMN)).child(row))
        .into_any_element()
}

/// The line about subagents still running between turns (FUG-592): the host's words, pressed to open the list. The dot
/// is static, so nothing redraws while it shows.
pub fn background(label: &str, on_press: impl Fn(&mut App) + 'static, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let text = div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(TEXT_SM))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(t.fg_muted)
        .child(SharedString::from(label.to_owned()));
    let row = h_flex()
        .id("background-agents")
        .min_h(px(LINE_QUIET))
        .px_1()
        .gap_2()
        .items_center()
        .child(icon_slot(Lucide::Bot, true, cx))
        .child(text)
        .child(icon_slot(Lucide::ChevronRight, false, cx));
    div()
        .flex_shrink_0()
        .px(px(GUTTER))
        .pb_2()
        .flex()
        .justify_center()
        .child(div().w_full().max_w(px(COLUMN)).flex().child(pressable(row, on_press, cx)))
        .into_any_element()
}

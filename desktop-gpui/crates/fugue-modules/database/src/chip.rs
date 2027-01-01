//! The chip of an environment label: its word, tinted by what the label means.

use gpui::prelude::*;
use gpui::{div, App, ElementId, IntoElement, SharedString};
use gpui_component::tooltip::Tooltip;
use ui_kit::{pill_of, px, shown_file_name, Tokens};

use crate::words::{label_tone, LabelTone};

/// The widest a chip is drawn: a long label of the user's own is cut, so that the name beside it can be read.
pub const CHIP_MAX_W: f32 = 88.0;

/// The whole label is in the tooltip.
pub fn env_chip(id: impl Into<ElementId>, label: &str, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let tone = match label_tone(label) {
        LabelTone::Success => t.tone_success,
        LabelTone::Info => t.tone_info,
        LabelTone::Warning => t.tone_warning,
        LabelTone::Danger => t.tone_danger,
        LabelTone::Custom => t.tone_merged(),
    };
    let whole = SharedString::from(shown_file_name(label));
    let word = div().min_w_0().truncate().child(whole.clone());
    div()
        .id(id)
        .flex()
        .min_w_0()
        .max_w(px(CHIP_MAX_W))
        .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
        .child(pill_of(word, tone.bg, tone.fg, cx).min_w_0().max_w_full().overflow_hidden())
}

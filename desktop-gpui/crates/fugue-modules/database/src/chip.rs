//! The chip of an environment label: its word, tinted by what the label means.

use gpui::{App, IntoElement};
use ui_kit::{pill, shown_file_name, Tokens};

use crate::words::{label_tone, LabelTone};

pub fn env_chip(label: &str, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let tone = match label_tone(label) {
        LabelTone::Success => t.tone_success,
        LabelTone::Info => t.tone_info,
        LabelTone::Warning => t.tone_warning,
        LabelTone::Danger => t.tone_danger,
        LabelTone::Custom => t.tone_merged(),
    };
    pill(shown_file_name(label), tone.bg, tone.fg, cx)
}

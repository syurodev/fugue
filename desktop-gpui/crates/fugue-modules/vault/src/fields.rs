//! Small builders the gate and the slot share: Kit inputs (masked or plain), a label over a field and an
//! error line. A masked input never draws its text; reading one copies the text out for a single send.

use fugue_store::SecretText;
use gpui::prelude::*;
use gpui::{div, App, Context, Div, Entity, FontWeight, SharedString, Window};
use gpui_component::input::InputState;
use gpui_component::v_flex;
use ui_kit::px;
use ui_kit::Tokens;

pub fn masked_input<V: 'static>(placeholder: &'static str, window: &mut Window, cx: &mut Context<V>) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(placeholder))
}

pub fn plain_input<V: 'static>(placeholder: &'static str, window: &mut Window, cx: &mut Context<V>) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

/// The typed text of a field that holds nothing secret (a name, a description), copied out.
pub fn text_of(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().to_string()
}

/// The typed text of a secret field, read from the input's borrowed buffer straight into a `SecretText`: one
/// copy, made once, with no intermediate string.
pub fn secret_of(input: &Entity<InputState>, cx: &App) -> SecretText {
    let rope = input.read(cx).text();
    SecretText::from_chunks(rope.len(), rope.chunks())
}

/// True when the field holds no text. Reads the length of the buffer and copies nothing.
pub fn is_blank(input: &Entity<InputState>, cx: &App) -> bool {
    input.read(cx).text().len() == 0
}

pub fn clear<V: 'static>(input: &Entity<InputState>, window: &mut Window, cx: &mut Context<V>) {
    input.update(cx, |input, cx| input.set_value("", window, cx));
}

/// `text-label` over a field.
pub fn labelled(label: &'static str, field: impl IntoElement, cx: &App) -> Div {
    let fg = Tokens::of(cx).fg;
    v_flex().w_full().gap_1().child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child(label)).child(field)
}

pub fn error_line(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(px(12.0)).text_color(Tokens::of(cx).tone_danger.fg).child(text.into())
}

pub fn muted_line(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(px(12.0)).text_color(Tokens::of(cx).fg_muted).child(text.into())
}

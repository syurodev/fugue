//! Small builders the gate and the slot share: Kit inputs (masked or plain), a label over a field and an
//! error line. A masked input never draws its text; reading one copies the text out for a single send.

use fugue_kit::Tokens;
use gpui::prelude::*;
use gpui::{div, px, App, Context, Div, Entity, FontWeight, SharedString, Window};
use gpui_component::input::InputState;
use gpui_component::v_flex;

pub fn masked_input<V: 'static>(placeholder: &'static str, window: &mut Window, cx: &mut Context<V>) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(placeholder))
}

pub fn plain_input<V: 'static>(placeholder: &'static str, window: &mut Window, cx: &mut Context<V>) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

/// The typed text, copied out. A secret is wrapped in a `SecretText` by the caller at once.
pub fn text_of(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().to_string()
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

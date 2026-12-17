//! The floating composer: a Kit multi-line input. Enter sends, Shift+Enter adds a line.
//!
//! The Kit input registers itself as the window's platform input handler, which is what lets the
//! desktop's input method (IBus, Fcitx5) compose into it; see the IME notes in the README.

use gpui::prelude::*;
use gpui::{px, Context, Entity, IntoElement, Render, Subscription, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{InputEvent, Textarea, TextareaState};
use gpui_component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit_assets::IconName as Lucide;

use crate::theme::Tokens;
use crate::transcript::Transcript;

const PLACEHOLDER: &str = "Message Fugue, / for commands";
const MAX_ROWS: usize = 8;
const RADIUS: f32 = 14.0;

pub struct Composer {
    input: Entity<TextareaState>,
    transcript: Entity<Transcript>,
    /// Sending is a write; the live app is read-only, so it stays off until a later step.
    send_enabled: bool,
    _subscription: Subscription,
}

impl Composer {
    pub fn new(transcript: Entity<Transcript>, send_enabled: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, MAX_ROWS).submit_on_enter(true).placeholder(PLACEHOLDER));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { secondary: false, shift: false }) {
                this.send(window, cx);
            }
        });
        Self { input, transcript, send_enabled, _subscription: subscription }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_owned();
        if !self.send_enabled || text.is_empty() {
            return;
        }
        self.input.update(cx, |input, cx| input.set_value("", window, cx));
        self.transcript.update(cx, |transcript, cx| transcript.send(text, cx));
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let send = Button::new("composer-send")
            .primary()
            .small()
            .icon(Lucide::ArrowUp)
            .rounded(px(RADIUS))
            .disabled(!self.send_enabled)
            .tooltip(if self.send_enabled { "Send" } else { "Sending comes in a later step" })
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_1()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(t.border_subtle)
            .bg(t.canvas_bg)
            .shadow_md()
            .child(Textarea::new(&self.input).appearance(false).bordered(false))
            .child(h_flex().justify_end().child(send))
    }
}

/// Pins the composer to the bottom of the slot, over the transcript.
pub fn floating(composer: &Entity<Composer>) -> impl IntoElement {
    gpui::div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(16.0))
        .px(px(20.0))
        .flex()
        .justify_center()
        .child(gpui::div().w_full().max_w(px(780.0)).child(composer.clone()))
}

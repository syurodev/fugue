//! The composer (FUG-413, FUG-414): a Kit multi-line input whose Enter does what the host says (send, steer while
//! the turn works, queue for the end of the turn, start a session from a draft), the host's reason when it is blocked, a Stop
//! button, the line of a prompt the vendor holds with its Cancel, the prompts the host holds, and the mode, model, effort and
//! workspace chips with the values the host offers. Shift+Enter adds a line.
//!
//! The text is emptied only when the host accepted the prompt (`ComposerEvent::Clear`); while a call is in flight
//! the buttons are disabled and a failure shows the host's reason above the input with the text kept. The Kit
//! input registers itself as the window's platform input handler, which is what lets the desktop's input method
//! (IBus, Fcitx5) compose into it; see the IME notes in the README.

use gpui::prelude::*;
use gpui::{div, App, Context, Entity, FocusHandle, Focusable as _, IntoElement, Render, SharedString, Subscription, Window};
use gpui_component::input::{InputEvent, TextareaState};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{failure_text, ComposerAction, ComposerEvent, ComposerStore, ComposerTarget, Transcript};
use ui_kit::px;
use ui_kit::{
    button, icon_button, labeled_icon_button, lucide, textarea, ButtonKind, ControlSize, Tokens, COMPOSER_MAX_W, GUTTER, ICON_SM,
    RADIUS_CARD, TEXT_SM,
};

const PLACEHOLDER: &str = "Message Fugue, / for commands";
const MAX_ROWS: usize = 8;

pub struct Composer {
    input: Entity<TextareaState>,
    pub(crate) store: Entity<ComposerStore>,
    /// The demo has no host: Send adds a local message to the synthetic transcript. `None` for the new-session draft,
    /// which belongs to no transcript.
    transcript: Option<Entity<Transcript>>,
    /// The key of the target the input holds the text of.
    shown: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Composer {
    /// The text field's focus handle, for a caller that moves the window's focus into the session.
    pub fn input_focus(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }

    /// The choice a new session starts with to be like the open one (the stopped banner's New session).
    pub fn new_session_choice(&self, cx: &App) -> Option<fugue_store::DraftChoice> {
        self.store.read(cx).state().same_again()
    }

    /// True while the input method holds an uncommitted composition in the field.
    pub fn is_composing(&self, cx: &App) -> bool {
        self.input.read(cx).is_composing()
    }

    /// The text the input holds now, for the app to keep when this composer's session is no longer shown.
    pub fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    pub fn new(store: Entity<ComposerStore>, transcript: Option<Entity<Transcript>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, MAX_ROWS).submit_on_enter(true).placeholder(PLACEHOLDER));
        let on_input = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::PressEnter { secondary: false, shift: false } => this.send(window, cx),
                // Send is off while the text is blank: it is drawn again as the text changes. The text is also
                // reported, so another window's view of the same composer shows it.
                InputEvent::Change => {
                    this.report_typed(cx);
                    cx.notify();
                }
                _ => {}
            }
        });
        let on_store = cx.subscribe_in(&store, window, |this, _, event: &ComposerEvent, window, cx| {
            if let ComposerEvent::Restore { key, text } = event {
                // Text handed on after this input was built: it goes below what the user typed since.
                if this.shown.as_deref() == Some(key.as_str()) {
                    let typed = this.input.read(cx).value().to_string();
                    let joined = if typed.trim().is_empty() { text.clone() } else { format!("{typed}\n{text}") };
                    this.input.update(cx, |input, cx| input.set_value(joined, window, cx));
                }
            }
            if let ComposerEvent::Typed { key, text } = event {
                // Another view of this composer was typed in: this one shows the same text.
                if this.shown.as_deref() == Some(key.as_str()) && this.input.read(cx).value().as_str() != text.as_str() {
                    this.input.update(cx, |input, cx| input.set_value(text.clone(), window, cx));
                }
            }
            if let ComposerEvent::Clear { key, text } = event {
                // The host accepted: only now is the text let go, and only if the input shows that target and still
                // holds what was sent (text typed since stays).
                let same = this.input.read(cx).value().trim_end() == text.as_str();
                if this.shown.as_deref() == Some(key.as_str()) && same {
                    this.input.update(cx, |input, cx| input.set_value("", window, cx));
                }
            }
        });
        let on_change = cx.observe_in(&store, window, |this, _, window, cx| this.sync(window, cx));
        let mut this = Self { input, store, transcript, shown: None, _subscriptions: vec![on_input, on_store, on_change] };
        this.sync(window, cx);
        this
    }

    /// Moves the input to the target the app wants: the text typed for the one left is kept, the text kept for the new one comes back.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).wants_other() {
            // A view built for a composer that another window's view already moved to its target: it starts with the text
            // that window's view reported.
            if self.shown.is_none() {
                self.shown = self.store.read(cx).state().key();
                let typed = self.shown.as_deref().and_then(|key| self.store.read(cx).typed_text(key)).map(str::to_owned);
                if let Some(text) = typed.filter(|text| !text.is_empty()) {
                    self.input.update(cx, |input, cx| input.set_value(text, window, cx));
                }
            }
            return;
        }
        let text = self.input.read(cx).value().to_string();
        let shown = self.shown.clone();
        let restored = self.store.update(cx, |store, cx| store.sync(shown.as_deref(), &text, cx));
        self.shown = self.store.read(cx).state().key();
        if let Some(text) = restored {
            self.input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }

    /// Tells the store what the input holds for the target it shows.
    fn report_typed(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.shown.clone() else { return };
        let text = self.input.read(cx).value().to_string();
        self.store.update(cx, |store, cx| store.typed(&key, &text, cx));
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        if !self.store.read(cx).is_live() {
            let text = text.trim().to_owned();
            if let (false, Some(transcript)) = (text.is_empty(), &self.transcript) {
                transcript.update(cx, |transcript, cx| transcript.send(text, cx));
                self.input.update(cx, |input, cx| input.set_value("", window, cx));
            }
            return;
        }
        // Not cleared here: the input is emptied by `ComposerEvent::Clear` once the host accepts.
        self.store.update(cx, |store, cx| store.submit(&text, cx));
    }
}

/// A line above the input: an icon and the host's words, set in by the same inset as the chips below.
fn note(icon: Lucide, text: impl Into<gpui::SharedString>, color: gpui::Hsla, cx: &App) -> gpui::Div {
    h_flex()
        .gap_2()
        .items_start()
        .px(px(ControlSize::Default.padding_x()))
        .text_size(px(TEXT_SM))
        .text_color(color)
        .child(div().flex_shrink_0().pt(px(1.0)).text_color(color).child(lucide(icon, ICON_SM, cx)))
        .child(div().flex_1().min_w_0().child(text.into()))
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let store = self.store.clone();
        let (live, st) = (store.read(cx).is_live(), store.read(cx).state());
        let (action, busy) = (st.action(), st.busy());
        let text = self.input.read(cx).value().to_string();
        let has_text = !text.trim().is_empty();
        let can_send = if live { st.can_submit(&text) } else { has_text };
        let send_tip: SharedString = if can_send {
            match action {
                Some(ComposerAction::Steer) => "Steer the response (Enter)",
                Some(ComposerAction::Queue) => "Queue until the turn ends (Enter)",
                Some(ComposerAction::Start) => "Start session (Enter)",
                _ => "Send (Enter)",
            }
            .into()
        } else if busy {
            "Waiting for the host".into()
        } else if let Some(reason) = st.blocked_reason() {
            reason.to_owned().into()
        } else if !has_text {
            "Type a message first".into()
        } else if let Some(hint) = st.draft().filter(|d| d.send_blocked && !d.send_hint.is_empty()) {
            hint.send_hint.clone().into()
        } else if let Some(text) = st.locked_text().filter(|text| !text.is_empty()) {
            text.to_owned().into()
        } else {
            "Not ready to send yet".into()
        };

        let mut notes = v_flex().gap_1();
        if let Some(code) = st.error() {
            let dismiss = {
                let store = store.clone();
                div()
                    .id("composer-dismiss-error")
                    .flex_shrink_0()
                    .cursor_pointer()
                    .text_color(t.fg_muted)
                    .child(lucide(Lucide::X, ICON_SM, cx))
                    .on_click(move |_, _, cx| store.update(cx, |s, cx| s.dismiss_error(cx)))
            };
            notes = notes.child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .child(div().flex_1().min_w_0().child(note(Lucide::TriangleAlert, failure_text(code), t.status_danger, cx)))
                    .child(dismiss),
            );
        } else if live && st.read_failed() && st.host().is_none() && matches!(st.target(), ComposerTarget::Session(_)) {
            notes = notes.child(note(Lucide::TriangleAlert, "Could not read this session's composer. It will retry.", t.fg_muted, cx));
        }
        if let Some(text) = st.locked_text().filter(|text| !text.is_empty()) {
            notes = notes.child(note(Lucide::Info, text.to_owned(), t.fg_muted, cx));
        } else if let Some(reason) = st.blocked_reason() {
            // The host's own sentence for why Enter sends nothing; the stopped session's line above is the same kind of text.
            notes = notes.child(note(Lucide::Info, reason.to_owned(), t.fg_muted, cx));
        }
        if let Some(draft) = st.draft() {
            if draft.send_blocked && !draft.send_hint.is_empty() {
                notes = notes.child(note(Lucide::TriangleAlert, draft.send_hint.clone(), t.status_warning, cx));
            }
            if !draft.effort_reset_note.is_empty() {
                notes = notes.child(note(Lucide::Info, draft.effort_reset_note.clone(), t.fg_muted, cx));
            }
        }

        let queued = st.queued().then(|| {
            let cancel_store = store.clone();
            h_flex()
                .gap_2()
                .items_center()
                .justify_between()
                .child(note(Lucide::Clock, "Queued. Waiting for the turn to start.", t.fg_muted, cx))
                .child(
                    button("composer-cancel-queued", "Cancel queued", ButtonKind::Ghost, ControlSize::Default)
                        .disabled(busy)
                        .on_click(move |_, _, cx| cancel_store.update(cx, |s, cx| s.cancel_queued(cx))),
                )
        });

        let chips = self.chips(cx);
        let on_send = cx.listener(|this, _, window, cx| this.send(window, cx));
        let labeled = match action {
            Some(ComposerAction::Steer) => Some(("Steer", Lucide::CornerDownRight)),
            Some(ComposerAction::Queue) => Some(("Queue", Lucide::Clock)),
            _ => None,
        };
        let send = if let Some((label, icon)) = labeled {
            labeled_icon_button("composer-send", label, ButtonKind::Primary, icon, ControlSize::Default, cx)
                .tooltip(send_tip)
                .on_click(on_send)
        } else {
            icon_button("composer-send", ButtonKind::Primary, Lucide::ArrowUp, "Send (Enter)", ControlSize::Default, cx, on_send)
                .tooltip(send_tip)
        }
        .disabled(!can_send);
        let stop = (live && st.working()).then(|| {
            let stop_store = store.clone();
            labeled_icon_button("composer-stop", "Stop", ButtonKind::Secondary, Lucide::Square, ControlSize::Default, cx)
                .tooltip("Stop the running turn")
                .on_click(move |_, _, cx| stop_store.update(cx, |s, cx| s.interrupt(cx)))
                .disabled(busy)
        });

        v_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_1()
            .rounded(px(RADIUS_CARD))
            .border_1()
            // The card sits on the canvas: its own fill and a firmer edge keep it visible in dark.
            .border_color(t.fg_subtle.opacity(0.35))
            .bg(t.surface_base)
            .shadow_md()
            .children(queued)
            .children(if live { crate::composer_queue::queue_list(&store, cx) } else { None })
            .child(notes)
            .child(textarea(&self.input, ControlSize::Default).appearance(false).bordered(false))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(h_flex().gap_1().children(chips))
                    .child(h_flex().gap_2().children(stop).child(send)),
            )
    }
}

/// The composer under the transcript, in the flow of the slot: it takes the height it needs (more lines, a reason, a held
/// prompt) and the transcript above gives that height up, so nothing of the transcript lies under it (FUG-420).
pub fn docked(composer: &Entity<Composer>) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px(px(GUTTER))
        .pb(px(16.0))
        .flex()
        .justify_center()
        .child(div().w_full().max_w(px(COMPOSER_MAX_W)).child(composer.clone()))
}

/// A new session: the title and the composer in the middle of the slot, where there is no transcript yet.
pub fn centered(
    title: impl Into<gpui::SharedString>,
    workspace: impl Into<gpui::SharedString>,
    composer: &Entity<Composer>,
    cx: &App,
) -> impl IntoElement {
    let t = Tokens::of(cx);
    let column = v_flex()
        .w_full()
        .items_center()
        .gap_4()
        .px(px(GUTTER))
        .child(
            v_flex()
                .items_center()
                .gap_1()
                .child(div().text_size(px(ui_kit::TEXT_BODY * 1.6)).text_color(t.fg).child(title.into()))
                .child(div().text_size(px(ui_kit::TEXT_BODY)).text_color(t.fg_muted).child(workspace.into())),
        )
        .child(div().w_full().max_w(px(COMPOSER_MAX_W)).child(composer.clone()));
    ui_kit::centered_scroll(("draft", composer.entity_id()), column)
}

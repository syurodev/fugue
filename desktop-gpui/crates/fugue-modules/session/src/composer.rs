//! The floating composer (FUG-413): a Kit multi-line input whose Enter does what the host's state says (send, steer
//! while the turn works, start a session from a draft), a Stop button, the queued line with its Cancel, and the mode,
//! model and effort chips with the values the host offers. Shift+Enter adds a line.
//!
//! The text is emptied only when the host accepted the prompt (`ComposerEvent::Clear`); while a call is in flight
//! the buttons are disabled and a failure shows the host's reason above the input with the text kept. The Kit
//! input registers itself as the window's platform input handler, which is what lets the desktop's input method
//! (IBus, Fcitx5) compose into it; see the IME notes in the README.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, px, App, Context, Entity, IntoElement, Render, Subscription, Window};
use gpui_component::input::{InputEvent, TextareaState};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_kit::{button, icon_button, lucide, textarea, ButtonKind, ControlSize, Tokens, ICON_SM, RADIUS_CARD, TEXT_SM};
use fugue_store::{failure_text, ComposerAction, ComposerEvent, ComposerStore, ComposerTarget, DraftView, ModelGroup, Transcript};

use crate::composer_menu::{menu_chip, MenuEntry};

const PLACEHOLDER: &str = "Message Fugue, / for commands";
const MAX_ROWS: usize = 8;

pub struct Composer {
    input: Entity<TextareaState>,
    store: Entity<ComposerStore>,
    /// The demo has no host: Send adds a local message to the synthetic transcript.
    transcript: Entity<Transcript>,
    /// The key of the target the input holds the text of.
    shown: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Composer {
    pub fn new(store: Entity<ComposerStore>, transcript: Entity<Transcript>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, MAX_ROWS).submit_on_enter(true).placeholder(PLACEHOLDER));
        let on_input = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { secondary: false, shift: false }) {
                this.send(window, cx);
            }
        });
        let on_store = cx.subscribe_in(&store, window, |this, _, event: &ComposerEvent, window, cx| {
            if let ComposerEvent::Clear(key) = event {
                // The host accepted: only now is the text let go, and only if the input shows that target.
                if this.shown.as_deref() == Some(key.as_str()) {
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

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        if !self.store.read(cx).is_live() {
            let text = text.trim().to_owned();
            if !text.is_empty() {
                self.transcript.update(cx, |transcript, cx| transcript.send(text, cx));
                self.input.update(cx, |input, cx| input.set_value("", window, cx));
            }
            return;
        }
        // Not cleared here: the input is emptied by `ComposerEvent::Clear` once the host accepts.
        self.store.update(cx, |store, cx| store.submit(&text, cx));
    }
}

/// A line above the input: an icon and the host's words.
fn note(icon: Lucide, text: impl Into<gpui::SharedString>, color: gpui::Hsla, cx: &App) -> impl IntoElement {
    h_flex()
        .gap_2()
        .items_start()
        .text_size(px(TEXT_SM))
        .text_color(color)
        .child(div_icon(icon, color, cx))
        .child(div().flex_1().min_w_0().child(text.into()))
}

fn div_icon(icon: Lucide, color: gpui::Hsla, cx: &App) -> gpui::Div {
    div().flex_shrink_0().pt(px(1.0)).text_color(color).child(lucide(icon, ICON_SM, cx))
}

/// The host's model rows of each group, as menu entries. A dimmed group (the host's reason) has rows nobody can pick.
fn model_entries(groups: &[ModelGroup], pick: &impl Fn(fugue_store::VendorKind, &str) -> Rc<dyn Fn(&mut App)>) -> Vec<MenuEntry> {
    let mut out = Vec::new();
    for group in groups {
        let reason = if group.reason.is_empty() && group.loading { "Loading models...".to_owned() } else { group.reason.clone() };
        out.push(MenuEntry::Header { title: group.title.clone(), reason });
        let row = |r: &fugue_store::ModelRow| MenuEntry::Row {
            label: r.label.clone(),
            sub: r.sub.clone(),
            checked: r.checked,
            on_pick: group.reason.is_empty().then(|| pick(group.vendor, &r.id)),
        };
        out.extend(group.rows.iter().map(row));
        if !group.more.is_empty() {
            out.push(MenuEntry::Header { title: "More models".into(), reason: String::new() });
            out.extend(group.more.iter().map(row));
        }
    }
    out
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let store = self.store.clone();
        let (live, st) = (store.read(cx).is_live(), store.read(cx).state());
        let (action, busy) = (st.action(), st.busy());
        let can_send = if live { action.is_some() && !busy } else { true };
        let send_tip = match action {
            Some(ComposerAction::Steer) => "Steer the response (Enter)",
            Some(ComposerAction::Start) => "Start session (Enter)",
            _ => "Send (Enter)",
        };

        let mut notes = v_flex().gap_1();
        if let Some(code) = st.error() {
            notes = notes.child(note(Lucide::TriangleAlert, failure_text(code), t.status_danger, cx));
        } else if live && st.read_failed() && st.host().is_none() && matches!(st.target(), ComposerTarget::Session(_)) {
            notes = notes.child(note(Lucide::TriangleAlert, "Could not read this session's composer. It will retry.", t.fg_muted, cx));
        }
        if let Some(text) = st.locked_text().filter(|text| !text.is_empty()) {
            notes = notes.child(note(Lucide::Info, text.to_owned(), t.fg_muted, cx));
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
                    button("composer-cancel-queued", "Cancel", ButtonKind::Ghost, ControlSize::Compact)
                        .disabled(busy)
                        .on_click(move |_, _, cx| cancel_store.update(cx, |s, cx| s.cancel_queued(cx))),
                )
        });

        let chips = self.chips(cx);
        let send_store = store.clone();
        let send = icon_button(
            "composer-send",
            ButtonKind::Primary,
            if action == Some(ComposerAction::Steer) { Lucide::CornerDownRight } else { Lucide::ArrowUp },
            send_tip,
            ControlSize::Compact,
            cx,
            cx.listener(move |this, _, window, cx| {
                let _ = &send_store;
                this.send(window, cx)
            }),
        )
        .disabled(!can_send);
        let stop = (live && st.working()).then(|| {
            let stop_store = store.clone();
            icon_button("composer-stop", ButtonKind::Secondary, Lucide::Square, "Stop", ControlSize::Compact, cx, move |_, _, cx| {
                stop_store.update(cx, |s, cx| s.interrupt(cx))
            })
            .disabled(busy)
        });

        v_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_1()
            .rounded(px(RADIUS_CARD))
            .border_1()
            .border_color(t.border_subtle)
            .bg(t.canvas_bg)
            .shadow_md()
            .children(queued)
            .child(notes)
            .child(textarea(&self.input, ControlSize::Default).appearance(false).bordered(false))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(h_flex().gap_1().children(chips))
                    .child(h_flex().gap_1().children(stop).child(send)),
            )
    }
}

impl Composer {
    /// The mode, model and effort chips of the shown target, from what the host offers.
    fn chips(&self, cx: &App) -> Vec<gpui::AnyElement> {
        let store = self.store.clone();
        let st = store.read(cx).state();
        if !store.read(cx).is_live() {
            return Vec::new();
        }
        let busy = st.busy();
        let mut chips = Vec::new();
        let on_open = {
            let store = store.clone();
            move |cx: &mut App| store.update(cx, |s, cx| s.open_model_menu(cx))
        };
        match st.target() {
            ComposerTarget::Draft(_) => {
                let Some(draft) = st.draft() else { return chips };
                chips.push(self.draft_model_chip(draft, busy, on_open, cx));
                if draft.effort_supported {
                    chips.push(self.effort_chip(draft, busy, cx));
                }
                let modes: Vec<(String, String, bool)> =
                    draft.modes.iter().map(|m| (m.id.clone(), m.label.clone(), m.label == draft.mode_chip.label)).collect();
                let pick_store = store.clone();
                chips.push(self.mode_chip(
                    &draft.mode_chip.label,
                    modes,
                    !busy,
                    move |id, cx| {
                        pick_store.update(cx, |s, cx| s.pick_draft_mode(id, cx));
                    },
                    cx,
                ));
            }
            ComposerTarget::Session(_) => {
                if let (Some(host), Some(info)) = (st.host(), st.info()) {
                    let modes: Vec<(String, String, bool)> =
                        host.modes.iter().map(|m| (m.id.clone(), m.label.clone(), m.id == info.permission_mode)).collect();
                    let pick_store = store.clone();
                    let enabled = !busy && !host.mode_chip.read_only;
                    chips.push(self.mode_chip(
                        &host.mode_chip.label,
                        modes,
                        enabled,
                        move |id, cx| {
                            pick_store.update(cx, |s, cx| s.set_mode(id, cx));
                        },
                        cx,
                    ));
                }
                if let Some(info) = st.info() {
                    let pick_store = store.clone();
                    let pick = move |_: fugue_store::VendorKind, id: &str| -> Rc<dyn Fn(&mut App)> {
                        let (store, id) = (pick_store.clone(), id.to_owned());
                        Rc::new(move |cx: &mut App| store.update(cx, |s, cx| s.set_model(&id, cx)))
                    };
                    let groups: Vec<ModelGroup> = st
                        .models()
                        .map(|d| d.groups.iter().filter(|g| Some(g.vendor) == info.vendor).cloned().collect())
                        .unwrap_or_default();
                    let entries = if groups.is_empty() {
                        vec![MenuEntry::Header { title: "Models".into(), reason: "Loading models...".into() }]
                    } else {
                        model_entries(&groups, &pick)
                    };
                    let label = if info.model.is_empty() { "Default model" } else { info.model.as_str() };
                    chips.push(menu_chip("composer-model", label, !busy, entries, on_open, cx).into_any_element());
                }
            }
            ComposerTarget::None => {}
        }
        chips
    }

    fn draft_model_chip(&self, draft: &DraftView, busy: bool, on_open: impl Fn(&mut App) + 'static, cx: &App) -> gpui::AnyElement {
        let store = self.store.clone();
        let pick = move |vendor: fugue_store::VendorKind, id: &str| -> Rc<dyn Fn(&mut App)> {
            let (store, id) = (store.clone(), id.to_owned());
            Rc::new(move |cx: &mut App| store.update(cx, |s, cx| s.pick_model(vendor, &id, cx)))
        };
        let label = if draft.chip_model.is_empty() { "Model" } else { draft.chip_model.as_str() };
        menu_chip("composer-model", label, !busy, model_entries(&draft.groups, &pick), on_open, cx).into_any_element()
    }

    fn effort_chip(&self, draft: &DraftView, busy: bool, cx: &App) -> gpui::AnyElement {
        let store = self.store.clone();
        let entries = draft
            .effort_options
            .iter()
            .map(|level| {
                let (store, id) = (store.clone(), level.id.clone());
                MenuEntry::Row {
                    label: level.label.clone(),
                    sub: String::new(),
                    checked: level.id == draft.choice.effort,
                    on_pick: Some(Rc::new(move |cx: &mut App| store.update(cx, |s, cx| s.pick_effort(&id, cx)))),
                }
            })
            .collect();
        let label = if draft.chip_effort.is_empty() { "Auto" } else { draft.chip_effort.as_str() };
        menu_chip("composer-effort", label, !busy, entries, |_| {}, cx).into_any_element()
    }

    fn mode_chip(
        &self,
        label: &str,
        modes: Vec<(String, String, bool)>,
        enabled: bool,
        pick: impl Fn(&str, &mut App) + 'static,
        cx: &App,
    ) -> gpui::AnyElement {
        let pick = Rc::new(pick);
        let entries = modes
            .into_iter()
            .map(|(id, label, checked)| {
                let pick = pick.clone();
                MenuEntry::Row { label, sub: String::new(), checked, on_pick: Some(Rc::new(move |cx: &mut App| pick(&id, cx))) }
            })
            .collect();
        let label = if label.is_empty() { "Mode" } else { label };
        menu_chip("composer-mode", label, enabled, entries, |_| {}, cx).into_any_element()
    }
}

/// Pins the composer to the bottom of the slot, over the transcript.
pub fn floating(composer: &Entity<Composer>) -> impl IntoElement {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(16.0))
        .px(px(20.0))
        .flex()
        .justify_center()
        .child(div().w_full().max_w(px(780.0)).child(composer.clone()))
}

/// A new session: the title and the composer in the middle of the slot, where there is no transcript yet.
pub fn centered(
    title: impl Into<gpui::SharedString>,
    workspace: impl Into<gpui::SharedString>,
    composer: &Entity<Composer>,
    cx: &App,
) -> impl IntoElement {
    let t = Tokens::of(cx);
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_4()
        .px(px(20.0))
        .child(
            v_flex()
                .items_center()
                .gap_1()
                .child(div().text_size(px(fugue_kit::TEXT_BODY * 1.6)).text_color(t.fg).child(title.into()))
                .child(div().text_size(px(fugue_kit::TEXT_BODY)).text_color(t.fg_muted).child(workspace.into())),
        )
        .child(div().w_full().max_w(px(780.0)).child(composer.clone()))
}

//! `VaultGateView`: the screen that stands in front of the app until the vault is unlocked (FUG-166 in Electron:
//! `VaultStartupGate.tsx`). It picks the screen from the store's `Gate`: checking, set up, the recovery key, unlock
//! or a status that could not be read. The forms are in `gate_forms.rs`. The app frame shows this view instead of the
//! rail and the slots while `VaultStore::gate()` is not `Open`, so no module view is drawn or opened behind it.

use fugue_store::{Gate, VaultEvent, VaultOp, VaultStore};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Div, Entity, FontWeight, IntoElement, Render, SharedString, Subscription, Window};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::v_flex;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{brand_mark, lucide, panel_card, waiting, Tokens};

use crate::fields::{clear, masked_input, muted_line};
use ui_kit::{centered_scroll, px};

pub struct VaultGateView {
    pub(crate) store: Entity<VaultStore>,
    pub(crate) passphrase: Entity<InputState>,
    pub(crate) confirm: Entity<InputState>,
    /// The unlock field: a passphrase, or the recovery key in recovery mode.
    pub(crate) secret: Entity<InputState>,
    /// The recovery key, shown read-only so it can be selected. Emptied when its panel closes.
    pub(crate) key: Entity<InputState>,
    pub(crate) recovery_mode: bool,
    pub(crate) saved: bool,
    /// The two passphrases differed when the user pressed Create: shown until either is edited.
    pub(crate) mismatch: bool,
    /// The screen drawn last, to see when the gate leaves a form that held typed text.
    shown: Gate,
    _subscriptions: Vec<Subscription>,
}

impl VaultGateView {
    /// True while the input method holds an uncommitted composition in a passphrase field.
    pub fn is_composing(&self, cx: &App) -> bool {
        [&self.passphrase, &self.confirm, &self.secret].into_iter().any(|field| field.read(cx).is_composing())
    }

    pub fn new(store: Entity<VaultStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let passphrase = masked_input("Master passphrase", window, cx);
        let confirm = masked_input("Confirm passphrase", window, cx);
        let secret = masked_input("Master passphrase", window, cx);
        let key = cx.new(|cx| InputState::new(window, cx));
        let mut subscriptions = vec![cx.observe_in(&store, window, |this, store, window, cx| {
            let gate = store.read(cx).gate();
            this.left_screen(gate, window, cx);
            cx.notify();
        })];
        subscriptions.push(cx.subscribe_in(&passphrase, window, |this, _, event: &InputEvent, _, cx| this.edited(event, cx)));
        subscriptions.push(cx.subscribe_in(&confirm, window, |this, _, event: &InputEvent, window, cx| {
            this.edited(event, cx);
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit_setup(window, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&secret, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => this.submit_unlock(window, cx),
            _ => {}
        }));
        // The key appears in its field once, when the setup that made it settles.
        subscriptions.push(cx.subscribe_in(&store, window, |this, store, event: &VaultEvent, window, cx| {
            if matches!(event, VaultEvent::Settled { op: VaultOp::Setup, ok: true }) {
                this.show_key(store.clone(), window, cx);
            }
        }));
        Self {
            store,
            passphrase,
            confirm,
            secret,
            key,
            recovery_mode: false,
            saved: false,
            mismatch: false,
            shown: Gate::Loading,
            _subscriptions: subscriptions,
        }
    }

    fn edited(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change) {
            self.mismatch = false;
            cx.notify();
        }
    }

    fn show_key(&mut self, store: Entity<VaultStore>, window: &mut Window, cx: &mut Context<Self>) {
        // One copy, straight from the store's text into the field's string.
        let Some(text) = store.read(cx).recovery_key().map(SharedString::from) else { return };
        self.saved = false;
        self.key.update(cx, |input, cx| input.set_value(text, window, cx));
    }

    /// When the gate leaves the setup or unlock form (the vault was unlocked from elsewhere, say) what was typed
    /// there is emptied, and focus leaves the field so the Kit's focus registry does not keep its state alive.
    fn left_screen(&mut self, gate: Gate, window: &mut Window, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.shown, gate);
        if before == gate || !matches!(before, Gate::Setup | Gate::Unlock) {
            return;
        }
        window.blur(cx);
        for input in [&self.passphrase, &self.confirm, &self.secret] {
            clear(input, window, cx);
        }
        self.recovery_mode = false;
        self.mismatch = false;
        let placeholder = "Master passphrase";
        self.secret.update(cx, |input, cx| input.set_placeholder(placeholder, window, cx));
    }

    /// The user confirmed the key: the field is emptied and the store drops the key.
    pub(crate) fn finish_recovery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.blur(cx);
        clear(&self.key, window, cx);
        self.saved = false;
        self.store.update(cx, |store, cx| store.close_recovery_key(cx));
    }
}

/// What one screen says: an icon, a title and a line under it.
pub(crate) fn heading(icon: Lucide, title: &'static str, line: impl Into<SharedString>, cx: &gpui::App) -> AnyElement {
    let title = div().pt_1().child(title);
    titled(lucide(icon, 20.0, cx), title, line, cx)
}

/// The heading of the two screens the app opens on, create and unlock: the Fugue mark stands where a status icon would,
/// with more room under it (its clear space). The button below still says what the screen does.
pub(crate) fn brand_heading(title: &'static str, line: impl Into<SharedString>, cx: &gpui::App) -> AnyElement {
    let title = div().pt_3().child(title);
    titled(brand_mark(cx), title, line, cx)
}

fn titled(face: impl IntoElement, title: Div, line: impl Into<SharedString>, cx: &gpui::App) -> AnyElement {
    let t = Tokens::of(cx);
    v_flex()
        .w_full()
        .gap_1()
        .child(face)
        .child(title.text_size(px(15.0)).font_weight(FontWeight::MEDIUM).text_color(t.fg))
        .child(muted_line(line, cx))
        .into_any_element()
}

impl Render for VaultGateView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let gate = self.store.read(cx).gate();
        let body: AnyElement = match gate {
            Gate::Open => return div().into_any_element(),
            Gate::Loading => waiting("vault-gate-wait", "Checking the vault\u{2026}", cx).into_any_element(),
            Gate::Setup => self.setup_card(window, cx),
            Gate::RecoveryKey => self.recovery_card(cx),
            Gate::Unlock => self.unlock_card(window, cx),
            Gate::KeyUnavailable => self.key_unavailable_card(cx),
            Gate::Failure => self.failure_card(cx),
        };
        let card = div().w_full().max_w(px(420.0)).child(panel_card(cx).gap_4().child(body));
        centered_scroll("vault-gate", div().w_full().flex().justify_center().p_6().child(card))
    }
}

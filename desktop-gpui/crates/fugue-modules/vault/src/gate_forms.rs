//! The cards of the gate (`VaultGate.tsx`, `RecoveryKeyPanel.tsx`): Create your vault, Unlock your vault (with a
//! switch to the recovery key), Save your recovery key, and the status failure with Retry.
//!
//! The host checks the passphrase (its length, the recovery key, the wait after failures). The only checks here are
//! conveniences that send nothing: the two passphrase fields must agree, and a button waits for its field.

use fugue_kit::Tokens;
use fugue_store::VaultOp;
use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, SharedString, Window};
use gpui_component::button::ButtonVariants as _;
use gpui_component::checkbox::Checkbox;
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use crate::controls::{vault_button, vault_input};
use crate::fields::{clear, error_line, labelled, muted_line, secret_of};
use crate::gate::{heading, VaultGateView};

impl VaultGateView {
    pub(crate) fn submit_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let passphrase = secret_of(&self.passphrase, cx);
        let confirm = secret_of(&self.confirm, cx);
        if passphrase.is_empty() {
            return;
        }
        if !passphrase.matches(&confirm) {
            self.mismatch = true;
            cx.notify();
            return;
        }
        drop(confirm);
        // The fields are emptied when the call is sent; a failure asks for them again.
        if self.store.update(cx, |store, cx| store.setup(passphrase, cx)) {
            clear(&self.passphrase, window, cx);
            clear(&self.confirm, window, cx);
        }
    }

    pub(crate) fn submit_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let secret = secret_of(&self.secret, cx);
        let recovery = self.recovery_mode;
        let sent =
            self.store.update(cx, |store, cx| if recovery { store.unlock_with_recovery(secret, cx) } else { store.unlock(secret, cx) });
        if sent {
            clear(&self.secret, window, cx);
        }
    }

    fn switch_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.recovery_mode = !self.recovery_mode;
        clear(&self.secret, window, cx);
        self.store.update(cx, |store, cx| store.clear_failure(cx));
        let placeholder = if self.recovery_mode { "Recovery key" } else { "Master passphrase" };
        self.secret.update(cx, |input, cx| input.set_placeholder(placeholder, window, cx));
    }

    pub(crate) fn setup_card(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.store.read(cx).state();
        let busy = state.is_busy(VaultOp::Setup);
        let failure = state.failure_of(&[VaultOp::Setup]).map(str::to_owned);
        let create = vault_button("vault-create")
            .primary()
            .label("Create vault")
            .icon(fugue_kit::lucide(Lucide::KeyRound, fugue_kit::ICON_SM, cx))
            .loading(busy)
            .disabled(busy)
            .on_click(cx.listener(|this, _, window, cx| this.submit_setup(window, cx)));
        v_flex()
            .w_full()
            .gap_3()
            .child(heading(Lucide::KeyRound, "Create your vault", "Choose a master passphrase to protect sessions and secrets.", cx))
            .child(labelled("Master passphrase", vault_input(&self.passphrase).disabled(busy), cx))
            .child(labelled("Confirm passphrase", vault_input(&self.confirm).disabled(busy), cx))
            .child(muted_line("At least 8 characters.", cx))
            .children(self.mismatch.then(|| error_line("The passphrases do not match.", cx)))
            .children(failure.map(|message| error_line(message, cx)))
            .child(create)
            .child(muted_line("You get a recovery key next. Without the passphrase or that key, the vault cannot be opened.", cx))
            .into_any_element()
    }

    pub(crate) fn unlock_card(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.store.read(cx).state();
        let busy = state.is_busy(VaultOp::Unlock) || state.is_busy(VaultOp::UnlockWithRecovery);
        let failure = state.failure_of(&[VaultOp::Unlock, VaultOp::UnlockWithRecovery]).map(str::to_owned);
        let wait = state.retry_after_seconds;
        let recovery = self.recovery_mode;
        let (title, line, label, field) = if recovery {
            (
                "Use your recovery key",
                "Enter the recovery key you saved when you created the vault.",
                "Unlock with recovery key",
                "Recovery key",
            )
        } else {
            ("Unlock your vault", "Enter your passphrase to open sessions and secrets.", "Unlock", "Master passphrase")
        };
        let note = match failure {
            Some(message) => Some(error_line(message, cx)),
            None if wait > 0 => Some(muted_line(format!("Too many attempts. Wait {wait}s before retrying."), cx)),
            None => None,
        };
        let unlock = vault_button("vault-unlock")
            .primary()
            .label(label)
            .icon(fugue_kit::lucide(Lucide::Lock, fugue_kit::ICON_SM, cx))
            .loading(busy)
            .disabled(busy)
            .on_click(cx.listener(|this, _, window, cx| this.submit_unlock(window, cx)));
        let switch = vault_button("vault-switch-mode")
            .link()
            .label(if recovery { "Use master passphrase" } else { "Use recovery key" })
            .disabled(busy)
            .on_click(cx.listener(|this, _, window, cx| this.switch_mode(window, cx)));
        v_flex()
            .w_full()
            .gap_3()
            .child(heading(Lucide::Lock, title, line, cx))
            .child(labelled(
                field,
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(vault_input(&self.secret).disabled(busy)))
                    .child(unlock),
                cx,
            ))
            .children(note)
            .child(div().flex().justify_center().child(switch))
            .into_any_element()
    }

    pub(crate) fn recovery_card(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let saved = self.saved;
        let key_box = div()
            .w_full()
            .rounded(px(8.0))
            .bg(t.fill_soft)
            .font_family("JetBrains Mono")
            .text_size(px(13.0))
            .child(vault_input(&self.key).readonly(true).appearance(false).bordered(false));
        v_flex()
            .w_full()
            .gap_3()
            .child(heading(
                Lucide::ShieldCheck,
                "Save your recovery key",
                "Shown once. It opens the vault if you forget your passphrase.",
                cx,
            ))
            .child(key_box)
            .child(Checkbox::new("vault-key-saved").label("I stored this key somewhere safe").checked(saved).on_click(cx.listener(
                |this, checked: &bool, _, cx| {
                    this.saved = *checked;
                    cx.notify();
                },
            )))
            .child(
                vault_button("vault-key-continue")
                    .primary()
                    .label("Continue")
                    .disabled(!saved)
                    .on_click(cx.listener(|this, _, window, cx| this.finish_recovery(window, cx))),
            )
            .into_any_element()
    }

    /// The vault exists but no recovery key could be shown. Nothing opens until the user has read this.
    pub(crate) fn key_unavailable_card(&mut self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .w_full()
            .gap_3()
            .child(heading(
                Lucide::TriangleAlert,
                "Recovery key not shown",
                "Your vault was created and your passphrase opens it, but its recovery key could not be shown, and it cannot be shown again. \
                 Keep your passphrase safe: without it the vault cannot be opened.",
                cx,
            ))
            .child(
                vault_button("vault-key-missing-continue")
                    .primary()
                    .label("I understand")
                    .on_click(cx.listener(|this, _, window, cx| this.finish_recovery(window, cx))),
            )
            .into_any_element()
    }

    pub(crate) fn failure_card(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let message: SharedString = self
            .store
            .read(cx)
            .state()
            .status_error
            .clone()
            .unwrap_or_else(|| "The vault is in a state this version of Fugue does not know.".into())
            .into();
        v_flex()
            .w_full()
            .gap_3()
            .child(heading(Lucide::TriangleAlert, "Vault status unavailable", message, cx))
            .child(
                vault_button("vault-status-retry")
                    .secondary()
                    .label("Retry")
                    .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.retry_status(cx)))),
            )
            .into_any_element()
    }
}

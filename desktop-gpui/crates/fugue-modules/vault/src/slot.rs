//! `VaultSlotView`: the vault slot (`VaultSlot.tsx`). A status card with Lock, the stored-secret list and the add,
//! replace and delete flows. With the gate in front it is drawn only while the vault is unlocked (or while a lost
//! connection keeps the app open); every mutating control is off in any other phase, and the list stays readable.
//! The form and the rows are in `secret_form.rs` and `secret_rows.rs`.

use fugue_store::{Secret, SecretScope, VaultEvent, VaultOp, VaultPhase, VaultStore};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, FontWeight, IntoElement, Render, SharedString, Subscription, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::scroll_y;
use ui_kit::{
    button, labeled_icon_button, lucide, panel_card, pill, waiting_rows, ButtonKind, ControlSize, Tokens, ICON_MD, ICON_SM, RADIUS_CARD,
};

use crate::fields::{error_line, muted_line};
use crate::groups::group_secrets;
use crate::secret_form::SecretForm;
use ui_kit::px;

pub struct VaultSlotView {
    pub(crate) store: Entity<VaultStore>,
    /// The workspace a new secret can be scoped to: its id and name.
    pub(crate) workspace: Option<(String, SharedString)>,
    pub(crate) form: Option<SecretForm>,
    /// The secret whose delete is waiting for a confirmation.
    pub(crate) confirm_delete: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl VaultSlotView {
    /// True while the input method holds an uncommitted composition in the open secret form.
    pub fn is_composing(&self, cx: &App) -> bool {
        self.form
            .as_ref()
            .is_some_and(|form| [&form.name, &form.description, &form.value].into_iter().any(|field| field.read(cx).is_composing()))
    }

    pub fn new(store: Entity<VaultStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe_in(&store, window, |this, store, window, cx| {
            // A vault that locks while the form is open takes the form, and the text in its fields, with it.
            if !store.read(cx).state().can_mutate_secrets() {
                if this.form.is_some() {
                    this.close_form(window, cx);
                }
                this.confirm_delete = None;
            }
            cx.notify();
        });
        let settled = cx.subscribe_in(&store, window, |this, _, event: &VaultEvent, window, cx| match event {
            VaultEvent::Settled { op: VaultOp::PutSecret, ok: true } => this.close_form(window, cx),
            VaultEvent::Settled { op: VaultOp::DeleteSecret, ok: true } => {
                this.confirm_delete = None;
                cx.notify();
            }
            VaultEvent::Settled { .. } => {}
        });
        Self { store, workspace: None, form: None, confirm_delete: None, _subscriptions: vec![observe, settled] }
    }

    /// The workspace new secrets can be scoped to (the selected session's, else the first), or none.
    pub fn set_workspace(&mut self, workspace: Option<(String, String)>, cx: &mut Context<Self>) {
        let workspace = workspace.map(|(id, name)| (id, SharedString::from(name)));
        if self.workspace != workspace {
            self.workspace = workspace;
            cx.notify();
        }
    }

    /// The workspace new secrets can be scoped to, as `set_workspace` was told it.
    pub fn workspace_id(&self) -> Option<&str> {
        self.workspace.as_ref().map(|(id, _)| id.as_str())
    }

    /// The slot was opened: the list is read again.
    pub fn opened(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.refresh_secrets(cx));
    }

    fn status_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let state = self.store.read(cx).state();
        let (label, tone) = match state.phase {
            VaultPhase::Unlocked => ("Unlocked", t.tone_success),
            VaultPhase::Locked => ("Locked", t.tone_warning),
            VaultPhase::NotConfigured => ("Not set up", t.tone_warning),
            VaultPhase::Loading | VaultPhase::Unknown => ("Unknown", t.tone_danger),
        };
        let locking = state.is_busy(VaultOp::Lock);
        let lock_error = state.failure_of(&[VaultOp::Lock]).map(str::to_owned);
        let lock = (state.phase == VaultPhase::Unlocked).then(|| {
            button("vault-lock", "Lock vault", ButtonKind::Secondary, ControlSize::Compact)
                .icon(lucide(Lucide::Lock, ICON_SM, cx))
                .loading(locking)
                .disabled(locking)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.store.update(cx, |store, cx| store.lock(cx));
                }))
        });
        panel_card(cx)
            .child(
                // In a narrow slot, or at a large text size, the text wraps and the state goes under it.
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex().min_w_0().gap_3().items_center().child(lucide(Lucide::KeyRound, ICON_MD, cx).flex_shrink_0()).child(
                            v_flex()
                                .min_w_0()
                                .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.fg).child("Host vault"))
                                .child(muted_line("Secrets stay encrypted in the local host", cx)),
                        ),
                    )
                    .child(h_flex().gap_2().items_center().child(pill(label, tone.bg, tone.fg, cx)).children(lock)),
            )
            .children(lock_error.map(|message| error_line(message, cx)))
            .into_any_element()
    }

    /// A banner line: the vault is not unlocked, or a read failed (with Retry).
    fn banners(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = Tokens::of(cx);
        let (danger, warn) = (t.tone_danger, t.tone_warning);
        let state = self.store.read(cx).state();
        let (status_error, secrets_error, phase) = (state.status_error.clone(), state.secrets_error.clone(), state.phase);
        let mut out = Vec::new();
        let banner = |tone: ui_kit::Tone, message: SharedString, retry: Option<AnyElement>| {
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .px_3()
                .py_2()
                .rounded(px(RADIUS_CARD))
                .bg(tone.bg)
                .text_color(tone.fg)
                .child(div().flex_1().min_w_0().text_size(px(12.0)).child(message))
                .children(retry)
                .into_any_element()
        };
        let retry = |id: &'static str, cx: &mut Context<Self>| {
            button(id, "Retry", ButtonKind::Secondary, ControlSize::Compact)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.store.update(cx, |store, cx| {
                        if id == "vault-slot-retry-status" {
                            store.retry_status(cx);
                        } else {
                            store.refresh_secrets(cx);
                        }
                    });
                }))
                .into_any_element()
        };
        if let Some(error) = status_error {
            out.push(banner(danger, error.into(), Some(retry("vault-slot-retry-status", cx))));
        }
        if let Some(error) = secrets_error {
            out.push(banner(danger, error.into(), Some(retry("vault-slot-retry-secrets", cx))));
        }
        let warning = match phase {
            VaultPhase::Locked => Some("Vault is locked — unlock to add, update, or delete secrets"),
            VaultPhase::NotConfigured => Some("Vault is not set up — create it to add, update, or delete secrets"),
            VaultPhase::Unknown => Some("Vault status is unavailable — secrets cannot be changed until it is known"),
            VaultPhase::Loading | VaultPhase::Unlocked => None,
        };
        if let Some(message) = warning {
            out.push(banner(warn, message.into(), None));
        }
        out
    }

    fn secrets_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let (fg, muted) = (t.fg, t.fg_muted);
        let state = self.store.read(cx).state();
        let mutable = state.can_mutate_secrets();
        let (workspace_id, workspace_name) = self.workspace.as_ref().map(|(id, name)| (id.clone(), name.to_string())).unwrap_or_default();
        let groups = group_secrets(&state.secrets, &workspace_id, &workspace_name);
        let add = labeled_icon_button("vault-add-secret", "Add secret", ButtonKind::Primary, Lucide::Plus, ControlSize::Compact, cx)
            .disabled(!mutable)
            .on_click(cx.listener(|this, _, window, cx| this.open_form(None, window, cx)));
        let sections: Vec<AnyElement> = groups
            .into_iter()
            .map(|group| {
                let rows: Vec<AnyElement> = group.secrets.iter().map(|secret| self.secret_row(secret, mutable, cx)).collect();
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(muted).child(group.title))
                    .children(rows.is_empty().then(|| muted_line("No secrets in this scope.", cx)))
                    .children(rows)
                    .into_any_element()
            })
            .collect();
        let form = self.form.is_some().then(|| self.form_card(window, cx));
        // "No secrets" is an answer: until the host gives it, a placeholder stands in the groups' place.
        let sections = if self.store.read(cx).secrets_pending() {
            vec![waiting_rows("vault-secrets-wait", "Loading secrets\u{2026}", cx).into_any_element()]
        } else {
            sections
        };
        v_flex()
            .w_full()
            .gap_3()
            .children(form)
            .child(
                panel_card(cx)
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child("Stored secrets"))
                            .child(add),
                    )
                    .children(sections),
            )
            .into_any_element()
    }

    pub(crate) fn existing(&self, secret_id: &str, cx: &Context<Self>) -> Option<Secret> {
        self.store.read(cx).state().secrets.iter().find(|s| s.secret_id == secret_id).cloned()
    }
}

impl Render for VaultSlotView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status_card(cx);
        let banners = self.banners(cx);
        let secrets = self.secrets_card(window, cx);
        // With a bar: at a large text size "Add secret" is below the fold, and nothing else would say so.
        scroll_y("vault-slot", window.viewport_size().height)
            .size_full()
            .child(v_flex().w_full().max_w(px(720.0)).gap_3().px_4().pt_2().pb_4().child(status).children(banners).child(secrets))
    }
}

/// Scope as the form's toggle words it.
pub(crate) fn scope_label(scope: SecretScope, workspace: &str) -> SharedString {
    match scope {
        SecretScope::Global => "Global".into(),
        SecretScope::Workspace if workspace.is_empty() => "Workspace".into(),
        SecretScope::Workspace => format!("Workspace · {workspace}").into(),
    }
}

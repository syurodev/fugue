//! The add and replace form of the vault slot (`SecretDialogs.tsx`), drawn inline above the list instead of in a
//! modal dialog. It exists only while open, so its fields are gone on close. The value is emptied the moment it is
//! sent; a failure asks for it again, and nothing about it is kept anywhere else.
//!
//! The host checks the name, the value's size and the description. The only checks here are conveniences: the button
//! waits for a name and a value, and the name is trimmed as Electron does.

use fugue_store::{NewSecret, Secret, SecretScope, VaultOp};
use gpui::prelude::*;
use gpui::{div, AnyElement, Context, Entity, FontWeight, SharedString, Window};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex, Disableable as _};
use ui_kit::{button, text_input, ButtonKind, ControlSize, Tokens};

use crate::fields::{clear, error_line, is_blank, labelled, masked_input, muted_line, plain_input, secret_of, text_of};
use crate::slot::{scope_label, VaultSlotView};
use ui_kit::px;

/// The open form: a new secret, or the replacement value of `existing`.
pub(crate) struct SecretForm {
    pub(crate) existing: Option<Secret>,
    pub(crate) scope: SecretScope,
    pub(crate) name: Entity<InputState>,
    pub(crate) description: Entity<InputState>,
    pub(crate) value: Entity<InputState>,
}

impl VaultSlotView {
    pub(crate) fn open_form(&mut self, existing: Option<Secret>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).state().can_mutate_secrets() {
            return;
        }
        self.store.update(cx, |store, cx| store.clear_failure(cx));
        let value = masked_input("Enter secret value", window, cx);
        let name = plain_input("API_TOKEN", window, cx);
        let description = plain_input("Description (optional)", window, cx);
        if let Some(secret) = &existing {
            name.update(cx, |input, cx| input.set_value(secret.name.clone(), window, cx));
            description.update(cx, |input, cx| input.set_value(secret.description.clone(), window, cx));
        }
        cx.subscribe_in(&value, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit_form(window, cx);
            }
        })
        .detach();
        let scope = existing.as_ref().map_or(SecretScope::Global, |s| s.scope);
        self.confirm_delete = None;
        self.form = Some(SecretForm { existing, scope, name, description, value });
        cx.notify();
    }

    /// Closes the form. Focus leaves its fields first, so the Kit's focus registry does not keep the typed state alive.
    pub(crate) fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.blur(cx);
        self.form = None;
        cx.notify();
    }

    fn pick_scope(&mut self, scope: SecretScope, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut().filter(|f| f.existing.is_none()) {
            form.scope = scope;
            cx.notify();
        }
    }

    pub(crate) fn submit_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        let (scope, scope_id) = match &form.existing {
            Some(secret) => (secret.scope, secret.scope_id.clone()),
            None if form.scope == SecretScope::Workspace => match &self.workspace {
                Some((id, _)) => (SecretScope::Workspace, id.clone()),
                None => return,
            },
            None => (SecretScope::Global, String::new()),
        };
        let name = text_of(&form.name, cx).trim().to_owned();
        let secret = NewSecret { scope, scope_id, name, description: text_of(&form.description, cx), value: secret_of(&form.value, cx) };
        let value = form.value.clone();
        if self.store.update(cx, |store, cx| store.put_secret(secret, cx)) {
            clear(&value, window, cx);
        }
    }

    pub(crate) fn form_card(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let Some(form) = &self.form else { return div().into_any_element() };
        let state = self.store.read(cx).state();
        let busy = state.is_busy(VaultOp::PutSecret);
        let failure = state.failure_of(&[VaultOp::PutSecret]).map(|m| format!("{m} Enter the value again to retry."));
        let replacing = form.existing.is_some();
        // Only lengths are read here, so no copy of the typed value is made per render.
        let has_value = !is_blank(&form.value, cx);
        let ready = has_value && (replacing || !form.name.read(cx).value().trim().is_empty());
        let title: SharedString = match &form.existing {
            Some(secret) => format!("Replace {}", secret.name).into(),
            None => "Add secret".into(),
        };
        let line = if replacing {
            "The new value replaces the stored one. The old value cannot be shown."
        } else {
            "The value is write-only: the host never shows it again."
        };
        let workspace_name = self.workspace.as_ref().map(|(_, name)| name.to_string()).unwrap_or_default();
        let scope = form.scope;
        let scopes = h_flex().gap_1().children([SecretScope::Global, SecretScope::Workspace].map(|option| {
            let id = if option == SecretScope::Global { "vault-scope-global" } else { "vault-scope-workspace" };
            let kind = if option == scope { ButtonKind::Primary } else { ButtonKind::Secondary };
            let button = button(id, scope_label(option, &workspace_name), kind, ControlSize::Default).disabled(busy);
            let button = if option == SecretScope::Workspace { button.disabled(busy || self.workspace.is_none()) } else { button };
            button.on_click(cx.listener(move |this, _, _, cx| this.pick_scope(option, cx)))
        }));
        let mut body = v_flex()
            .w_full()
            .gap_3()
            .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.fg).child(title))
            .child(muted_line(line, cx));
        if !replacing {
            body = body
                .child(labelled("Scope", scopes, cx))
                .child(labelled("Name", text_input(&form.name, ControlSize::Default).disabled(busy), cx))
                .child(labelled("Description (optional)", text_input(&form.description, ControlSize::Default).disabled(busy), cx));
        }
        body = body
            .child(labelled("Secret value", text_input(&form.value, ControlSize::Default).disabled(busy), cx))
            .children(failure.map(|m| error_line(m, cx)));
        let actions = h_flex()
            .gap_2()
            .justify_end()
            .child(
                button("vault-form-cancel", "Cancel", ButtonKind::Ghost, ControlSize::Default)
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.close_form(window, cx))),
            )
            .child(
                button("vault-form-save", if replacing { "Replace" } else { "Add secret" }, ButtonKind::Primary, ControlSize::Default)
                    .loading(busy)
                    .disabled(busy || !ready)
                    .on_click(cx.listener(|this, _, window, cx| this.submit_form(window, cx))),
            );
        ui_kit::panel_card(cx).child(body.child(actions)).into_any_element()
    }
}

//! One stored secret's row in the vault slot (`SecretStore.tsx`): its name, scope, description and update time, with
//! Replace and Delete. It is write-only: no row has a way to show or copy a value. Delete asks for a confirmation
//! in the row.

use fugue_store::{Secret, SecretScope, VaultOp};
use gpui::prelude::*;
use gpui::{div, AnyElement, Context, SharedString};
use gpui_component::{h_flex, v_flex, Disableable as _};
use ui_kit::{button, pill, ButtonKind, ControlSize, Tokens};

use crate::fields::{error_line, muted_line};
use crate::groups::format_updated;
use crate::slot::VaultSlotView;
use ui_kit::px;

impl VaultSlotView {
    pub(crate) fn secret_row(&mut self, secret: &Secret, mutable: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let state = self.store.read(cx).state();
        let confirming = self.confirm_delete.as_deref() == Some(secret.secret_id.as_str());
        let deleting = confirming && state.is_busy(VaultOp::DeleteSecret);
        let delete_error = confirming.then(|| state.failure_of(&[VaultOp::DeleteSecret]).map(str::to_owned)).flatten();
        let (scope_text, tone) = match secret.scope {
            SecretScope::Workspace => ("Workspace", t.tone_info),
            SecretScope::Global => ("Global", t.tone_neutral),
        };
        let id = secret.secret_id.clone();
        let actions = if confirming {
            let delete_id = id.clone();
            h_flex()
                .gap_1()
                .child(
                    button(SharedString::from(format!("delete-cancel-{id}")), "Cancel", ButtonKind::Ghost, ControlSize::Compact)
                        .disabled(deleting)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_delete = None;
                            this.store.update(cx, |store, cx| store.clear_failure(cx));
                            cx.notify();
                        })),
                )
                .child(
                    button(SharedString::from(format!("delete-confirm-{id}")), "Delete secret", ButtonKind::Danger, ControlSize::Compact)
                        .loading(deleting)
                        .disabled(deleting || !mutable)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.store.update(cx, |store, cx| store.delete_secret(&delete_id, cx));
                        })),
                )
        } else {
            let (replace_id, delete_id) = (id.clone(), id.clone());
            h_flex()
                .gap_1()
                .child(
                    button(SharedString::from(format!("replace-{id}")), "Replace", ButtonKind::Secondary, ControlSize::Compact)
                        .disabled(!mutable)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let existing = this.existing(&replace_id, cx);
                            this.open_form(existing, window, cx);
                        })),
                )
                .child(
                    button(SharedString::from(format!("delete-{id}")), "Delete", ButtonKind::Danger, ControlSize::Compact)
                        .disabled(!mutable)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.form.is_some() {
                                this.close_form(window, cx);
                            }
                            this.store.update(cx, |store, cx| store.clear_failure(cx));
                            this.confirm_delete = Some(delete_id.clone());
                            cx.notify();
                        })),
                )
        };
        v_flex()
            .w_full()
            .py_1()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div().font_family("JetBrains Mono").text_size(px(12.0)).text_color(t.fg).child(secret.name.clone()),
                                    )
                                    .child(pill(scope_text, tone.bg, tone.fg, cx)),
                            )
                            .children((!secret.description.is_empty()).then(|| muted_line(secret.description.clone(), cx)))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(t.fg_muted)
                                    .child(format!("Updated {}", format_updated(secret.updated_at_ms))),
                            ),
                    )
                    .child(actions),
            )
            .children(confirming.then(|| muted_line("Sessions that use this secret lose access to it. This cannot be undone.", cx)))
            .children(delete_error.map(|m| error_line(m, cx)))
            .into_any_element()
    }
}

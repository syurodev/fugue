//! The secret question of the Inbox (FUG-418): a saved secret picked from the vault (global ones and those of the card's
//! workspace), or a value typed once that may be saved to the vault under a name and a scope.
//!
//! The wording comes from the card's `SecretForm`; the only text of its own is the two mode buttons and the vault-locked line.
//! The value's field is masked, its text never drawn or kept outside the field, and read once to send (`CardInputs::read_secret`).
//! Which secrets are offered is the vault store's list filtered to global + the card's workspace; a pick that is no longer
//! offered does not count.

use fugue_store::{ApprovalEntry, QuestionDraft, QuestionForm, Secret, SecretMode, SecretScope};
use gpui::prelude::*;
use gpui::{div, AnyElement, Context, IntoElement, SharedString};
use gpui_component::{h_flex, v_flex, Disableable as _};
use ui_kit::{button, checkbox, text_input, ButtonKind, ControlSize, Tokens, SCROLL_MAX_LIST, TEXT_SM};

use crate::inbox_slot::InboxSlotView;
use ui_kit::px;

impl InboxSlotView {
    /// The saved secrets this card may use: global ones, and those of the workspace the host named for it.
    fn offered(&self, entry: &ApprovalEntry, cx: &gpui::App) -> Vec<Secret> {
        let workspace =
            entry.request.card.questions.iter().find_map(|q| q.secret_form.as_ref().map(|s| s.workspace_id.clone())).unwrap_or_default();
        let state = self.vault.read(cx).state();
        if !state.can_mutate_secrets() {
            return Vec::new();
        }
        state
            .secrets
            .iter()
            .filter(|s| s.scope == SecretScope::Global || (!workspace.is_empty() && s.scope_id == workspace))
            .cloned()
            .collect()
    }

    pub(crate) fn offered_ids(&self, request_id: &str, cx: &gpui::App) -> Vec<String> {
        let state = self.approvals.read(cx).state();
        state.entry(request_id).map(|e| self.offered(e, cx).into_iter().map(|s| s.secret_id).collect()).unwrap_or_default()
    }

    pub(crate) fn is_offered(&self, entry: &ApprovalEntry, secret_id: &str, cx: &gpui::App) -> bool {
        self.offered(entry, cx).iter().any(|s| s.secret_id == secret_id)
    }

    pub(crate) fn secret_block(&self, entry: &ApprovalEntry, form: &QuestionForm, draft: &QuestionDraft, cx: &Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let Some(wording) = form.secret_form.as_ref() else { return div().into_any_element() };
        let busy = entry.busy();
        let (request_id, question_id) = (entry.request.request_id.clone(), form.question_id.clone());
        let unlocked = self.vault.read(cx).state().can_mutate_secrets();
        let muted = |text: SharedString| div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(text);
        let mut block = v_flex().w_full().min_w_0().gap_2().child(muted(SharedString::from(wording.requirement_text.clone())));

        // Enter a value, or pick one that is saved.
        let modes = h_flex().gap_1().children(
            [(SecretMode::Enter, "enter", &wording.enter_mode_label), (SecretMode::Saved, "saved", &wording.saved_mode_label)].map(
                |(mode, key, label)| {
                    let kind = if draft.mode == mode { ButtonKind::Primary } else { ButtonKind::Secondary };
                    let (store, rid, qid) = (self.approvals.clone(), request_id.clone(), question_id.clone());
                    let inputs_clear = self.inputs.get(&request_id).and_then(|c| c.question(&question_id)).and_then(|q| q.secret.clone());
                    button(
                        format!("inbox-mode-{request_id}-{question_id}-{key}"),
                        SharedString::from(label.clone()),
                        kind,
                        ControlSize::Default,
                    )
                    .disabled(busy || (mode == SecretMode::Saved && !unlocked))
                    .on_click(move |_, window, cx| {
                        // Leaving "enter" drops the typed value: the field is emptied with it.
                        if mode == SecretMode::Saved {
                            if let Some(field) = &inputs_clear {
                                field.update(cx, |input, cx| input.set_value("", window, cx));
                            }
                        }
                        store.update(cx, |s, cx| s.edit_draft(&rid, |d| d.set_mode(&qid, mode), cx));
                    })
                },
            ),
        );
        block = block.child(modes);
        let fields = self.inputs.get(&request_id).and_then(|c| c.question(&question_id));
        if draft.mode == SecretMode::Enter {
            if let Some(value) = fields.and_then(|q| q.secret.as_ref()) {
                block =
                    block.child(self.labelled(wording.value_label.as_ref(), text_input(value, ControlSize::Default).disabled(busy), cx));
                if fugue_store::too_long(form, draft) {
                    block = block.child(crate::inbox_question::too_long_line(form, cx));
                }
            }
            let (store, rid, qid) = (self.approvals.clone(), request_id.clone(), question_id.clone());
            let save = checkbox(
                format!("inbox-save-{request_id}-{question_id}"),
                SharedString::from(wording.save_label.clone()),
                draft.save && unlocked,
                ControlSize::Default,
                move |on, _, cx| store.update(cx, |s, cx| s.edit_draft(&rid, |d| d.set_save(&qid, on), cx)),
            )
            .disabled(busy || !unlocked);
            block = block.child(save);
            if draft.save && unlocked {
                block = block.child(self.save_target(entry, form, draft, cx));
            }
        } else {
            block = block.child(self.saved_picker(entry, form, draft, cx));
        }
        block.into_any_element()
    }

    fn labelled(&self, label: &str, field: impl IntoElement, cx: &Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        v_flex()
            .w_full()
            .gap_1()
            .child(div().text_size(px(TEXT_SM)).text_color(t.fg).child(SharedString::from(label.to_owned())))
            .child(field)
            .into_any_element()
    }

    /// The name and scope a typed secret is saved under. The workspace scope is off unless the host named the workspace.
    fn save_target(&self, entry: &ApprovalEntry, form: &QuestionForm, draft: &QuestionDraft, cx: &Context<Self>) -> AnyElement {
        let Some(wording) = form.secret_form.as_ref() else { return div().into_any_element() };
        let busy = entry.busy();
        let (request_id, question_id) = (entry.request.request_id.clone(), form.question_id.clone());
        let mut col = v_flex().w_full().gap_2();
        if let Some(name) = self.inputs.get(&request_id).and_then(|c| c.question(&question_id)).and_then(|q| q.name.as_ref()) {
            col = col.child(self.labelled(wording.name_label.as_ref(), text_input(name, ControlSize::Default).disabled(busy), cx));
        }
        let scopes = h_flex().gap_1().children(
            [(SecretScope::Global, &wording.scope_global_label), (SecretScope::Workspace, &wording.scope_workspace_label)].map(
                |(scope, label)| {
                    let kind = if draft.save_scope == scope { ButtonKind::Primary } else { ButtonKind::Secondary };
                    let (store, rid, form) = (self.approvals.clone(), request_id.clone(), form.clone());
                    let off = busy || (scope == SecretScope::Workspace && wording.workspace_id.is_empty());
                    button(
                        format!("inbox-scope-{request_id}-{question_id}-{scope:?}"),
                        SharedString::from(label.clone()),
                        kind,
                        ControlSize::Default,
                    )
                    .disabled(off)
                    .on_click(move |_, _, cx| store.update(cx, |s, cx| s.edit_draft(&rid, |d| d.set_save_scope(&form, scope), cx)))
                },
            ),
        );
        col.child(self.labelled(wording.scope_label.as_ref(), scopes, cx)).into_any_element()
    }

    /// The saved secrets this card may use, one button each.
    fn saved_picker(&self, entry: &ApprovalEntry, form: &QuestionForm, draft: &QuestionDraft, cx: &Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let Some(wording) = form.secret_form.as_ref() else { return div().into_any_element() };
        let busy = entry.busy();
        let (request_id, question_id) = (entry.request.request_id.clone(), form.question_id.clone());
        let secrets = self.offered(entry, cx);
        if secrets.is_empty() {
            return div()
                .text_size(px(TEXT_SM))
                .text_color(t.fg_muted)
                .child(SharedString::from(wording.no_saved_secrets_text.clone()))
                .into_any_element();
        }
        let list = secrets.into_iter().map(|secret| {
            let scope = if secret.scope == SecretScope::Workspace { &wording.scope_workspace_label } else { &wording.scope_global_label };
            let label = SharedString::from(fugue_store::ltr(&format!(
                "{} ({})",
                secret.name,
                scope.trim_matches(|c| matches!(c, '\u{200E}' | '\u{202D}' | '\u{202C}'))
            )));
            let picked = draft.picked.as_deref() == Some(secret.secret_id.as_str());
            let kind = if picked { ButtonKind::Primary } else { ButtonKind::Secondary };
            let (store, rid, qid, id) = (self.approvals.clone(), request_id.clone(), question_id.clone(), secret.secret_id.clone());
            button(format!("inbox-secret-{request_id}-{question_id}-{id}"), label, kind, ControlSize::Default)
                .disabled(busy)
                .on_click(move |_, _, cx| store.update(cx, |s, cx| s.edit_draft(&rid, |d| d.pick(&qid, Some(id.clone())), cx)))
        });
        ui_kit::scroll_y(format!("inbox-secrets-{request_id}-{question_id}"), px(SCROLL_MAX_LIST))
            .flex()
            .flex_col()
            .gap_1()
            .children(list)
            .into_any_element()
    }
}

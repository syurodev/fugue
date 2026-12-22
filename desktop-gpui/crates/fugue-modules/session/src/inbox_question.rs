//! A question card of the Inbox (FUG-418): the host's heading, each question with its options and free text, the host's cancel
//! action and its submit label.
//!
//! Submit is on exactly when the store's draft says every rule of the host holds (`Draft::can_submit`) and the card is idle; a
//! text over the limit shows the host's `too_long_message`. The card words none of this: a question with the requirement
//! `unanswerable` shows only the cancel action. Every host text is drawn in full, left to right.

use fugue_store::{answer_failure_text, too_long, ApprovalEntry, QuestionDraft, QuestionForm, Requirement};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, IntoElement, SharedString, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{button, lucide, pressable, text_input, ButtonKind, ControlSize, Tokens, GAP_TIGHT, ICON_SM, TEXT_BODY, TEXT_SM};

use crate::approval_card;
use crate::inbox_slot::InboxSlotView;
use ui_kit::px;

impl InboxSlotView {
    pub(crate) fn question_card(&self, entry: &ApprovalEntry, cx: &Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let card = &entry.request.card;
        let request_id = entry.request.request_id.clone();
        let mut body = ui_kit::panel_card(cx).child(approval_card::heading_line(entry, Lucide::CircleQuestionMark, cx));
        // The card's own prompt repeats the questions' wording (it is the read-only row's text), so only the forms are drawn.
        if !card.body.is_empty() {
            body = body.child(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(SharedString::from(card.body.clone())));
        }
        if card.has_hidden_characters {
            body = body.child(approval_card::warning(crate::approval_preview::HIDDEN_CHARACTERS, cx));
        }
        if card.has_rtl_characters {
            body = body.child(approval_card::warning(crate::approval_preview::RTL_CHARACTERS, cx));
        }
        if card.mixed_script {
            body = body.child(approval_card::warning(crate::approval_preview::MIXED_SCRIPT, cx));
        }
        for form in &card.questions {
            let draft = entry.draft.get(&form.question_id).cloned().unwrap_or_default();
            body = body.child(self.question_block(entry, form, &draft, cx));
        }
        let busy = entry.busy();
        let can_submit = entry.draft.can_submit(&card.questions, &|id| self.is_offered(entry, id, cx));
        let answerable = card.questions.iter().all(|q| q.requirement != Requirement::Unanswerable);
        let mut row = h_flex().w_full().gap_2().flex_wrap().items_center();
        if answerable {
            let id = request_id.clone();
            row = row.child(
                button(
                    format!("inbox-submit-{request_id}"),
                    SharedString::from(card.submit_label.clone()),
                    ButtonKind::Primary,
                    ControlSize::Default,
                )
                .disabled(busy || !can_submit)
                .tab_stop(false)
                .on_click(cx.listener(move |this, _, window, cx| this.submit(&id, window, cx))),
            );
        }
        if let Some(cancel) = &card.cancel_action {
            let (store, id, action) = (self.approvals.clone(), request_id.clone(), cancel.id.clone());
            row = row.child(
                button(
                    format!("inbox-cancel-{request_id}"),
                    SharedString::from(cancel.label.clone()),
                    ButtonKind::Secondary,
                    ControlSize::Default,
                )
                .disabled(busy)
                .on_click(move |_, _, cx| store.update(cx, |s, cx| s.answer(&id, &action, cx))),
            );
        }
        if busy {
            row = row.child(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(SharedString::from(card.answering_label.clone())));
        }
        body = body.child(row);
        if let Some(code) = &entry.error {
            body = body.child(div().text_size(px(TEXT_SM)).text_color(t.status_danger).child(answer_failure_text(code)));
        }
        body.into_any_element()
    }

    fn question_block(&self, entry: &ApprovalEntry, form: &QuestionForm, draft: &QuestionDraft, cx: &Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let busy = entry.busy();
        let mut block = v_flex().w_full().min_w_0().gap_2();
        if !form.header.is_empty() {
            block = block.child(
                div()
                    .text_size(px(TEXT_SM))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(t.fg_muted)
                    .child(SharedString::from(form.header.clone())),
            );
        }
        if !form.prompt.is_empty() {
            block = block.child(div().text_size(px(TEXT_BODY)).text_color(t.fg).child(SharedString::from(form.prompt.clone())));
        }
        if form.secret {
            return block.child(self.secret_block(entry, form, draft, cx)).into_any_element();
        }
        for option in &form.options {
            let chosen = draft.options.contains(&option.id);
            block = block.child(self.option_row(
                entry,
                form,
                &option.id,
                SharedString::from(option.label.clone()),
                SharedString::from(option.description.clone()),
                chosen,
                busy,
                cx,
            ));
        }
        if let Some(input) =
            self.inputs.get(&entry.request.request_id).and_then(|c| c.question(&form.question_id)).and_then(|q| q.text.as_ref())
        {
            block = block.child(text_input(input, ControlSize::Default).disabled(busy));
            if too_long(form, draft) {
                block = block.child(too_long_line(form, cx));
            }
        }
        block.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn option_row(
        &self,
        entry: &ApprovalEntry,
        form: &QuestionForm,
        option_id: &str,
        label: SharedString,
        description: SharedString,
        chosen: bool,
        busy: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = Tokens::of(cx);
        let (store, request_id, question_id, option, multi) =
            (self.approvals.clone(), entry.request.request_id.clone(), form.question_id.clone(), option_id.to_owned(), form.multi_select);
        let icon = match (multi, chosen) {
            (true, true) => Lucide::SquareCheck,
            (true, false) => Lucide::Square,
            (false, true) => Lucide::CircleCheck,
            (false, false) => Lucide::Circle,
        };
        let mut text = v_flex().min_w_0().gap(px(GAP_TIGHT)).child(div().text_size(px(TEXT_BODY)).text_color(t.fg).child(label.clone()));
        if !description.is_empty() {
            text = text.child(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(description.clone()));
        }
        let row = h_flex()
            .id(SharedString::from(format!("inbox-option-{request_id}-{question_id}-{option_id}")))
            .w_full()
            .gap_2()
            .px_2()
            .py_2()
            .items_start()
            .when(chosen, |el| el.bg(t.selected_wash))
            .child(lucide(icon, ICON_SM, cx).text_color(if chosen { t.fg } else { t.icon_muted }))
            .child(text);
        if busy {
            return row.opacity(0.6).into_any_element();
        }
        pressable(
            row,
            move |cx: &mut App| {
                store.update(cx, |s, cx| s.edit_draft(&request_id, |d| d.toggle_option(&question_id, &option, multi), cx));
            },
            cx,
        )
        .into_any_element()
    }

    /// Sends the answer. The typed secret values are read once, inside the call, and every secret field is emptied after it,
    /// so a failed answer asks for the value again.
    pub(crate) fn submit(&mut self, request_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let offered = self.offered_ids(request_id, cx);
        let Some(inputs) = self.inputs.get(request_id) else { return };
        let sent = self.approvals.update(cx, |store, cx| {
            store.submit(request_id, &|id| offered.iter().any(|o| o == id), |question, cx| inputs.read_secret(question, cx), cx)
        });
        if sent {
            inputs.clear_secrets(window, cx);
        }
    }
}

/// The host's `too_long_message`, in the same tone wherever a limit is passed.
pub(crate) fn too_long_line(form: &QuestionForm, cx: &gpui::App) -> gpui::Div {
    div().text_size(px(TEXT_SM)).text_color(Tokens::of(cx).status_danger).child(SharedString::from(form.too_long_message.clone()))
}

//! The waiting requests as `ListPending` answers them: each view with its card. The port of
//! `interaction_card.go` and `interaction_card_form.go`. Building cards takes milliseconds: call
//! this on a blocking thread.

use fugue_approvalcard::{build_cards, ApprovalCard, CardAction, CardPreview, QuestionForm, SecretForm, View, ViewOption, ViewQuestion};
use fugue_interaction::Ticket;
use fugue_proto::generated::fugue::interaction::v1 as pb;

fn number(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn action(action: CardAction) -> pb::CardAction {
    pb::CardAction {
        id: action.id,
        label: action.label,
        outcome: action.outcome.to_owned(),
        option_id: Some(action.option_id).filter(|id| !id.is_empty()),
        emphasis: action.emphasis.to_owned(),
        explanation: action.explanation,
        ..Default::default()
    }
}

fn preview(preview: CardPreview) -> pb::CardPreview {
    pb::CardPreview {
        text: preview.text,
        language: preview.language.to_owned(),
        full_input: preview.full_input,
        full_input_is_detail: preview.full_input_is_detail,
        full_input_omitted: preview.full_input_omitted,
        hidden_field_count: number(preview.hidden_field_count),
        has_hidden_characters: preview.has_hidden_characters,
        has_rtl_characters: preview.has_rtl_characters,
        text_truncated: preview.text_truncated,
        full_input_truncated: preview.full_input_truncated,
        ..Default::default()
    }
}

fn secret_form(form: SecretForm) -> pb::SecretForm {
    pb::SecretForm {
        requirement_text: form.requirement_text,
        value_label: form.value_label.to_owned(),
        value_placeholder: form.value_placeholder.to_owned(),
        save_label: form.save_label.to_owned(),
        name_label: form.name_label.to_owned(),
        name_placeholder: form.name_placeholder.to_owned(),
        scope_label: form.scope_label.to_owned(),
        scope_global_label: form.scope_global_label.to_owned(),
        scope_workspace_label: form.scope_workspace_label.to_owned(),
        workspace_id: form.workspace_id,
        enter_mode_label: form.enter_mode_label.to_owned(),
        saved_mode_label: form.saved_mode_label.to_owned(),
        no_saved_secrets_text: form.no_saved_secrets_text.to_owned(),
        ..Default::default()
    }
}

fn form(form: QuestionForm) -> pb::QuestionForm {
    let options = form
        .options
        .into_iter()
        .map(|o| pb::QuestionOption {
            id: o.id,
            label: o.label,
            label_truncated: o.label_truncated,
            description: o.description,
            description_truncated: o.description_truncated,
            ..Default::default()
        })
        .collect();
    let mut out = pb::QuestionForm {
        question_id: form.question_id,
        header: form.header,
        header_truncated: form.header_truncated,
        prompt: form.prompt,
        prompt_truncated: form.prompt_truncated,
        options,
        multi_select: form.multi_select,
        accepts_text: form.accepts_text,
        secret: form.secret,
        max_text_bytes: number(form.max_text_bytes),
        too_long_message: form.too_long_message,
        text_placeholder: form.text_placeholder.to_owned(),
        requirement: form.requirement.to_owned(),
        ..Default::default()
    };
    if let Some(secret) = form.secret_form {
        *out.secret_form.get_or_insert_default() = secret_form(secret);
    }
    out
}

fn card(card: ApprovalCard) -> pb::ApprovalCard {
    let mut out = pb::ApprovalCard {
        title: card.title,
        summary: card.summary,
        summary_truncated: card.summary_truncated,
        has_hidden_characters: card.has_hidden_characters,
        has_rtl_characters: card.has_rtl_characters,
        mixed_script: card.mixed_script,
        actions: card.actions.into_iter().map(action).collect(),
        worker_label: card.worker_label,
        prompt: card.prompt,
        prompt_truncated: card.prompt_truncated,
        kind: card.kind.to_owned(),
        heading: card.heading.to_owned(),
        body: card.body,
        body_truncated: card.body_truncated,
        questions: card.questions.into_iter().map(form).collect(),
        submit_label: card.submit_label.to_owned(),
        deny_note_max_bytes: number(card.deny_note_max_bytes),
        answering_label: card.answering_label.to_owned(),
        team_proposal_note: card.team_proposal_note.to_owned(),
        ..Default::default()
    };
    let risk = out.risk.get_or_insert_default();
    (risk.level, risk.careful) = (card.risk.level.to_owned(), card.risk.careful);
    (risk.label, risk.tone) = (card.risk.label, card.risk.tone.to_owned());
    *out.preview.get_or_insert_default() = preview(card.preview);
    if let Some(cancel) = card.cancel {
        *out.cancel_action.get_or_insert_default() = action(cancel);
    }
    out
}

fn option(option: ViewOption) -> pb::Option {
    pb::Option { id: option.id, label: option.label, description: option.description, ..Default::default() }
}

fn question(question: ViewQuestion) -> pb::Question {
    pb::Question {
        question_id: question.question_id,
        prompt: question.prompt,
        header: question.header,
        options: question.options.into_iter().map(option).collect(),
        multi_select: question.multi_select,
        allow_text: question.allow_text,
        secret: question.secret,
        ..Default::default()
    }
}

fn request(view: View, built: ApprovalCard) -> pb::PendingRequest {
    let mut out = pb::PendingRequest {
        request_id: view.request_id,
        incarnation: view.incarnation,
        session_id: view.session_id,
        tool: view.tool,
        worker_id: view.worker_id,
        kind: view.kind,
        risk: view.risk,
        env_tag: view.env_tag,
        summary: view.summary,
        detail: view.detail,
        body: view.body,
        offered_outcomes: view.offered_outcomes.into_iter().map(str::to_owned).collect(),
        options: view.options.into_iter().map(option).collect(),
        grant_scope_label: view.grant_scope_label,
        questions: view.questions.into_iter().map(question).collect(),
        ..Default::default()
    };
    *out.card.get_or_insert_default() = card(built);
    out
}

/// A card that cannot show all of the input says so, with the input's size.
fn say_size(view: &View, mut card: ApprovalCard) -> ApprovalCard {
    if card.preview.full_input_truncated || card.preview.full_input_omitted {
        let note = format!("The input is {} bytes; this card cannot show all of it.", view.detail.len());
        if !card.summary.is_empty() {
            card.summary.push(' ');
        }
        card.summary.push_str(&note);
    }
    card
}

pub(super) fn pending_requests(tickets: &[Ticket]) -> Vec<pb::PendingRequest> {
    let views: Vec<View> = tickets.iter().map(View::of).collect();
    let cards = build_cards(&views);
    views
        .into_iter()
        .zip(cards)
        .map(|(view, card)| {
            let card = say_size(&view, card);
            request(view, card)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(bytes: usize) -> View {
        View { kind: "confirm".to_owned(), detail: "x".repeat(bytes), ..View::default() }
    }

    #[test]
    fn a_card_that_cannot_show_all_of_the_input_says_its_size() {
        let whole = say_size(&view(10), ApprovalCard::default());
        assert_eq!(whole.summary, "");
        let mut cut = ApprovalCard { summary: "Write a file".to_owned(), ..ApprovalCard::default() };
        cut.preview.full_input_omitted = true;
        let cut = say_size(&view(300_000), cut);
        assert_eq!(cut.summary, "Write a file The input is 300000 bytes; this card cannot show all of it.");
    }
}

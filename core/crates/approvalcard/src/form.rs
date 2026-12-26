//! The answer form of a question or select request. The port of `approval_card_form.go`. Text is
//! escaped like the rest of the card; option ids stay raw.

use fugue_interaction::{MAX_ANSWER_BYTES, MAX_PROMPT_BYTES, MAX_SECRET_ANSWER_BYTES};

use crate::actions::tell_apart;
use crate::escape::{escape, escape_marked};
use crate::model::{ApprovalCard, CardAction, QuestionForm, QuestionFormOption, SecretForm};
use crate::view::{View, ViewQuestion};
use crate::{EXPLAIN_MAX_BYTES, TEXT_MAX_BYTES};

/// Fills what a request that is not a confirm carries beyond the shared card.
pub(crate) fn apply(view: &View, card: &mut ApprovalCard) {
    let body = escape(&view.body, MAX_PROMPT_BYTES, true);
    card.body_truncated = body.truncated;
    card.body = card.show(body);
    match card.kind {
        "question" => {
            card.questions = view.questions.iter().map(|question| question_form(question, &view.workspace_id, card)).collect();
            card.cancel = Some(cancel_action(&view.offered_outcomes));
            card.submit_label = "Submit answer";
        }
        "select" => card.actions = select_actions(view, card),
        "team_proposal" => card.team_proposal_note = "Team proposals are not answered in the Inbox yet.",
        _ => {}
    }
}

/// Deny when the host offers a denial and no cancel, else Cancel.
fn cancel_action(offered: &[&str]) -> CardAction {
    let (id, label, outcome, emphasis) = if !offered.contains(&"cancelled") && offered.contains(&"denied") {
        ("deny", "Deny", "denied", "danger")
    } else {
        ("cancel", "Cancel", "cancelled", "secondary")
    };
    CardAction { id: id.to_string(), label: label.to_string(), outcome, emphasis, ..CardAction::default() }
}

/// One action per option and a denial: the outcomes a selection accepts.
fn select_actions(view: &View, card: &mut ApprovalCard) -> Vec<CardAction> {
    let mut actions: Vec<CardAction> = view
        .options
        .iter()
        .enumerate()
        .map(|(at, option)| CardAction {
            id: format!("select_{}", at + 1),
            label: card.show(escape_marked(&option.label, EXPLAIN_MAX_BYTES, true)),
            outcome: "allowed_once",
            option_id: option.id.clone(),
            emphasis: "secondary",
            explanation: card.show(escape_marked(&option.description, EXPLAIN_MAX_BYTES, true)),
        })
        .collect();
    tell_apart(actions.iter_mut().map(|a| &mut a.label), &["Deny"]);
    actions.push(CardAction {
        id: "deny".to_string(),
        label: "Deny".to_string(),
        outcome: "denied",
        emphasis: "danger",
        ..CardAction::default()
    });
    actions
}

fn question_form(question: &ViewQuestion, workspace_id: &str, card: &mut ApprovalCard) -> QuestionForm {
    let header = escape(&question.header, MAX_PROMPT_BYTES, true);
    let prompt = escape(&question.prompt, MAX_PROMPT_BYTES, true);
    let mut form = QuestionForm {
        question_id: question.question_id.clone(),
        multi_select: question.multi_select,
        secret: question.secret,
        accepts_text: question.allow_text && !question.secret,
        header_truncated: header.truncated,
        prompt_truncated: prompt.truncated,
        ..QuestionForm::default()
    };
    form.header = card.show(header);
    form.prompt = card.show(prompt);
    for option in &question.options {
        let label = escape(&option.label, EXPLAIN_MAX_BYTES, true);
        let description = escape(&option.description, TEXT_MAX_BYTES, true);
        form.options.push(QuestionFormOption {
            id: option.id.clone(),
            label_truncated: label.truncated,
            label: card.show(label),
            description_truncated: description.truncated,
            description: card.show(description),
        });
    }
    tell_apart(form.options.iter_mut().map(|o| &mut o.label), &[]);
    if question.secret {
        form.max_text_bytes = MAX_SECRET_ANSWER_BYTES;
        form.too_long_message = format!("Secret exceeds the {} KiB limit.", MAX_SECRET_ANSWER_BYTES / 1024);
        form.requirement = "secret";
        form.secret_form = Some(secret_form(workspace_id));
        return form;
    }
    form.max_text_bytes = MAX_ANSWER_BYTES;
    form.too_long_message = format!("Answer exceeds the {} KiB limit.", MAX_ANSWER_BYTES / 1024);
    form.requirement = match (form.options.is_empty(), form.accepts_text, form.multi_select) {
        (true, false, _) => "unanswerable",
        (true, true, _) => "text",
        (false, true, true) => "options_or_text",
        (false, true, false) => "option_or_text",
        (false, false, true) => "options",
        (false, false, false) => "option",
    };
    if form.accepts_text {
        form.text_placeholder = "Type your answer…";
    }
    form
}

fn secret_form(workspace_id: &str) -> SecretForm {
    SecretForm {
        requirement_text: format!(
            "Pick a saved secret, or enter a value (up to {} KiB). Add a name if you want to save it.",
            MAX_SECRET_ANSWER_BYTES / 1024
        ),
        value_label: "Secret value",
        value_placeholder: "Enter secret value",
        save_label: "Save to Secret Store",
        name_label: "Secret name",
        name_placeholder: "API_TOKEN",
        scope_label: "Scope",
        scope_global_label: "Global",
        scope_workspace_label: "Workspace",
        workspace_id: workspace_id.to_string(),
        enter_mode_label: "Enter value",
        saved_mode_label: "Saved secret",
        no_saved_secrets_text: "No saved secrets are available for this request.",
    }
}

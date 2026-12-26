//! What the user is shown of a request of the vendor.

use fugue_interaction::{vendor_operation_key, Binding, Choice, Kind, Question, Spec};
use fugue_vendor_contract::{Asker, QuestionItem, QuestionOption, ServerRequest, ServerRequestKind};

use super::super::vendor::Asking;
use super::relay::CAN_USE_TOOL;

fn choice(option: &QuestionOption) -> Choice {
    let id = if option.key.is_empty() { &option.label } else { &option.key };
    Choice { id: id.clone(), label: option.label.clone(), description: option.description.clone() }
}

fn choices(request: &ServerRequest) -> Vec<Choice> {
    if !request.option_details.is_empty() {
        return request
            .option_details
            .iter()
            .map(|option| Choice { id: option.id.clone(), label: option.name.clone(), description: option.kind.clone() })
            .collect();
    }
    request.options.iter().map(|option| Choice { id: option.clone(), label: option.clone(), description: String::new() }).collect()
}

fn question(question: &QuestionItem) -> Question {
    Question {
        id: question.id.clone(),
        question: question.question.clone(),
        header: question.header.clone(),
        options: question.options.iter().map(choice).collect(),
        multi_select: question.multi_select,
        secret: question.secret,
    }
}

/// The request the user is shown for `asking`; `None` when it cannot be shown.
pub(super) fn spec(asking: &Asking) -> Option<Spec> {
    let request = &asking.request;
    let operation_id = vendor_operation_key(&asking.session_id, &asking.turn_id, &request.request_id).ok()?;
    let confirm = request.kind == ServerRequestKind::Confirm;
    // A question nobody was given the text of cannot be answered: any answer would allow.
    if !confirm && request.questions.is_empty() {
        return None;
    }
    let mut binding = Binding {
        session_id: asking.session_id.clone(),
        workspace_id: asking.workspace_id.clone(),
        turn_id: asking.turn_id.clone(),
        vendor_request_id: request.request_id.clone(),
        worker_id: request.worker_id.clone(),
        ..Binding::default()
    };
    if let Asker::Subagent(asker) = &request.asker {
        binding.worker_name.clone_from(&asker.description);
    }
    // Claude's summary is the tool's own name: the card titles itself with it.
    if confirm && request.method == CAN_USE_TOOL {
        binding.tool_name.clone_from(&request.summary);
    }
    let summary = if request.summary.is_empty() { request.method.clone() } else { request.summary.clone() };
    Some(Spec {
        operation_id,
        kind: if confirm { Kind::Confirm } else { Kind::Question },
        summary,
        detail: if confirm { request.detail.reveal().to_owned() } else { String::new() },
        risk: String::new(),
        grant_scope_label: String::new(),
        relayed: true,
        offers: Vec::new(),
        options: if confirm { choices(request) } else { Vec::new() },
        questions: if confirm { Vec::new() } else { request.questions.iter().map(question).collect() },
        body: String::new(),
        expires_at: None,
        binding,
    })
}

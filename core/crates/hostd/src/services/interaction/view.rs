//! What the `interaction` topic carries, byte for byte what the Go host writes: the view of a
//! waiting request. The port of `interaction_views.go`.

use fugue_approvalcard::{View, ViewOption, ViewQuestion};
use fugue_interaction::{Owner, Ticket};
use serde::Serialize;

use super::super::vendor::go_json;

#[derive(Serialize)]
struct Choice<'a> {
    id: &'a str,
    label: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    description: &'a str,
}

#[derive(Serialize)]
struct Question<'a> {
    question_id: &'a str,
    prompt: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    header: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    options: Vec<Choice<'a>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    multi_select: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    allow_text: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    secret: bool,
}

#[derive(Serialize)]
struct Pending<'a> {
    request_id: &'a str,
    incarnation: &'a str,
    session_id: &'a str,
    tool: &'a str,
    kind: &'a str,
    risk: &'a str,
    env_tag: &'a str,
    summary: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    detail: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    worker_id: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    workspace_id: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    body: &'a str,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    offered_outcomes: &'a [&'static str],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    options: Vec<Choice<'a>>,
    #[serde(skip_serializing_if = "str::is_empty")]
    grant_scope_label: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    questions: Vec<Question<'a>>,
}

fn choices(options: &[ViewOption]) -> Vec<Choice<'_>> {
    options.iter().map(|o| Choice { id: &o.id, label: &o.label, description: &o.description }).collect()
}

fn question(question: &ViewQuestion) -> Question<'_> {
    Question {
        question_id: &question.question_id,
        prompt: &question.prompt,
        header: &question.header,
        options: choices(&question.options),
        multi_select: question.multi_select,
        allow_text: question.allow_text,
        secret: question.secret,
    }
}

fn pending(view: &View) -> Pending<'_> {
    Pending {
        request_id: &view.request_id,
        incarnation: &view.incarnation,
        session_id: &view.session_id,
        tool: &view.tool,
        kind: &view.kind,
        risk: &view.risk,
        env_tag: &view.env_tag,
        summary: &view.summary,
        detail: &view.detail,
        worker_id: &view.worker_id,
        workspace_id: &view.workspace_id,
        body: &view.body,
        offered_outcomes: &view.offered_outcomes,
        options: choices(&view.options),
        grant_scope_label: &view.grant_scope_label,
        questions: view.questions.iter().map(question).collect(),
    }
}

/// The payload of a `requested` event.
pub(super) fn requested(ticket: &Ticket) -> Vec<u8> {
    go_json(&pending(&View::of(ticket)))
}

/// Every waiting request, oldest first; none once the owner is gone.
pub(super) fn snapshot(owner: Option<&Owner>) -> Vec<u8> {
    let views: Vec<View> = owner.map_or_else(Vec::new, |owner| owner.pending().iter().map(View::of).collect());
    go_json(&views.iter().map(pending).collect::<Vec<_>>())
}

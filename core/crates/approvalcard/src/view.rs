//! A pending request as a client may see it: the fields of `PendingRequest`. The port of
//! `interaction_views.go`.

use fugue_interaction::{Choice, Ticket};

/// An option offered to the user.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ViewOption {
    pub id: String,
    pub label: String,
    pub description: String,
}

/// One question of a question request.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ViewQuestion {
    pub question_id: String,
    pub prompt: String,
    pub header: String,
    pub options: Vec<ViewOption>,
    pub multi_select: bool,
    pub allow_text: bool,
    pub secret: bool,
}

/// A pending request.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct View {
    pub request_id: String,
    pub incarnation: String,
    pub session_id: String,
    pub tool: String,
    pub kind: String,
    pub risk: String,
    pub env_tag: String,
    pub summary: String,
    pub detail: String,
    pub worker_id: String,
    /// What the subagent that asks was started to do; empty for the lead.
    pub worker_name: String,
    /// The workspace of the request's binding; empty when it names none.
    pub workspace_id: String,
    pub body: String,
    pub offered_outcomes: Vec<&'static str>,
    pub options: Vec<ViewOption>,
    pub grant_scope_label: String,
    pub questions: Vec<ViewQuestion>,
}

fn options(choices: &[Choice]) -> Vec<ViewOption> {
    choices
        .iter()
        .map(|choice| ViewOption { id: choice.id.clone(), label: choice.label.clone(), description: choice.description.clone() })
        .collect()
}

impl View {
    /// The view of a ticket. It holds no answer and no secret.
    pub fn of(ticket: &Ticket) -> Self {
        let request = &*ticket.request;
        let binding = &request.binding;
        let first = request.questions.first();
        let summary = match first {
            Some(question) if request.summary.is_empty() => &question.question,
            _ => &request.summary,
        };
        let top = match first {
            Some(question) if request.options.is_empty() => &question.options,
            _ => &request.options,
        };
        let questions = request.questions.iter().map(|q| ViewQuestion {
            question_id: q.id.clone(),
            prompt: q.question.clone(),
            header: q.header.clone(),
            options: options(&q.options),
            multi_select: q.multi_select,
            allow_text: true,
            secret: q.secret,
        });
        Self {
            request_id: ticket.request_id.clone(),
            incarnation: ticket.incarnation.clone(),
            session_id: binding.session_id.clone(),
            tool: binding.tool_name.clone(),
            worker_id: binding.worker_id.clone(),
            worker_name: binding.worker_name.clone(),
            workspace_id: binding.workspace_id.clone(),
            kind: request.kind.as_str().to_string(),
            risk: request.risk.clone(),
            env_tag: binding.env_tag.clone(),
            summary: summary.clone(),
            detail: request.detail.clone(),
            body: request.body.clone(),
            offered_outcomes: ticket.offered().into_iter().map(|outcome| outcome.as_str()).collect(),
            options: options(top),
            grant_scope_label: request.grant_scope_label.clone(),
            questions: questions.collect(),
        }
    }
}

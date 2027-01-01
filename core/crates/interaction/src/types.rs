//! The shapes of a request, its answer and its ticket. None of them prints its content.

use std::fmt;
use std::sync::Arc;
use std::time::SystemTime;

use fugue_platform::redact::Secret;

/// The supported request shapes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Confirm,
    Select,
    Question,
    /// Something the user is asked to do. It allows nothing: it is declined, or started through
    /// [`crate::Owner::start`] and never by an answer.
    Action,
}

impl Kind {
    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Confirm => "confirm",
            Self::Select => "select",
            Self::Question => "question",
            Self::Action => "action",
        }
    }
}

/// The terminal state of a request. Only [`Outcome::AllowedOnce`] and
/// [`Outcome::AllowedSession`] allow a tool of Fugue to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    AllowedOnce,
    AllowedSession,
    Denied,
    Cancelled,
    Unavailable,
    Expired,
    Answered,
    /// The user started what a [`Kind::Action`] asks for.
    Started,
}

impl Outcome {
    const ALL: [Self; 8] = [
        Self::AllowedOnce,
        Self::AllowedSession,
        Self::Denied,
        Self::Cancelled,
        Self::Unavailable,
        Self::Expired,
        Self::Answered,
        Self::Started,
    ];

    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AllowedOnce => "allowed_once",
            Self::AllowedSession => "allowed_session",
            Self::Denied => "denied",
            Self::Cancelled => "cancelled",
            Self::Unavailable => "unavailable",
            Self::Expired => "expired",
            Self::Answered => "answered",
            Self::Started => "started",
        }
    }

    /// The outcome with this wire value; anything else is none.
    pub fn parse(wire: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|outcome| outcome.as_str() == wire)
    }
}

/// One choice of a select request, of a question or of a vendor's request, shown as it is.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub description: String,
}

/// One question of a question request. The text is written by a model.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Question {
    pub id: String,
    pub question: String,
    pub header: String,
    pub options: Vec<Choice>,
    pub multi_select: bool,
    pub secret: bool,
}

/// The user's reply to one question.
#[derive(Clone, Default)]
pub struct Answer {
    pub question_id: String,
    pub option_ids: Vec<String>,
    pub text: String,
    /// Only for a secret question. It leaves the owner once, to whoever delivers the answer.
    pub secret_value: Option<Secret<Vec<u8>>>,
}

/// The exact execution a request is about. A receipt is good only for the binding it was issued
/// for. A request of Fugue's own tool fills the check fields; a relayed vendor request fills the
/// session, the turn and the vendor's request id and leaves the check fields empty.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Binding {
    pub session_id: String,
    pub workspace_id: String,
    pub invocation_id: String,
    pub attempt_id: String,
    pub check_generation: u64,
    pub tool_name: String,
    pub grant_scope_key: String,
    pub has_target: bool,
    pub args_digest: String,
    pub target_revision: String,
    pub env_tag: String,
    pub turn_id: String,
    pub vendor_request_id: String,
    /// The vendor worker that asked. Display only.
    pub worker_id: String,
    /// What the subagent that asked was started to do; empty for the lead. Untrusted, display
    /// only.
    pub worker_name: String,
}

/// What to ask. The content is what the user is shown, and it never changes afterwards: the same
/// operation with other content is a different request.
#[derive(Clone, Default)]
pub struct Spec {
    pub operation_id: String,
    pub kind: Kind,
    pub summary: String,
    /// The whole tool input of a relayed confirm, as the vendor wrote it.
    pub detail: String,
    /// `read`, `write`, `destructive`, `external`, or empty when nothing is known.
    pub risk: String,
    pub grant_scope_label: String,
    /// A vendor's request: the options are the vendor's, no grant and no receipt is ever made,
    /// and the answer is delivered back once.
    pub relayed: bool,
    /// The outcomes offered on a confirm of Fugue's own tool.
    pub offers: Vec<Outcome>,
    pub options: Vec<Choice>,
    pub questions: Vec<Question>,
    pub body: String,
    pub expires_at: Option<SystemTime>,
    pub binding: Binding,
}

impl Spec {
    /// The content it holds.
    pub(crate) fn bytes(&self) -> usize {
        let options = |options: &[Choice]| options.iter().map(|o| o.id.len() + o.label.len() + o.description.len()).sum::<usize>();
        let questions: usize = self.questions.iter().map(|q| q.id.len() + q.question.len() + q.header.len() + options(&q.options)).sum();
        let b = &self.binding;
        let binding = [
            &b.session_id,
            &b.workspace_id,
            &b.invocation_id,
            &b.attempt_id,
            &b.tool_name,
            &b.grant_scope_key,
            &b.args_digest,
            &b.target_revision,
            &b.env_tag,
            &b.turn_id,
            &b.vendor_request_id,
            &b.worker_id,
            &b.worker_name,
        ];
        let own = [&self.operation_id, &self.summary, &self.detail, &self.risk, &self.grant_scope_label, &self.body];
        own.into_iter().chain(binding).map(String::len).sum::<usize>() + options(&self.options) + questions
    }

    /// Whether both ask exactly the same. The deadline is not part of what is asked. An action that
    /// ended keeps no body, so it is known by the rest.
    pub(crate) fn same_request(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.risk == other.risk
            && self.grant_scope_label == other.grant_scope_label
            && self.binding == other.binding
            && self.relayed == other.relayed
            && self.summary == other.summary
            && self.detail == other.detail
            && (self.body == other.body || (self.kind == Kind::Action && self.body.is_empty()))
            && self.offers == other.offers
            && self.options == other.options
            && self.questions == other.questions
    }
}

/// How a request ended.
#[derive(Clone)]
pub struct Resolution {
    pub outcome: Outcome,
    pub at: SystemTime,
    /// The user stopped the turn: a vendor request then answers as cancelled.
    pub turn_cancelled: bool,
    pub selected_option: String,
    /// The note of a denial, or the message of a relayed choice.
    pub text: String,
    pub answers: Vec<Answer>,
    pub receipt_id: String,
    /// The client connection that answered, for the log. Empty for an expiry or a cancel.
    pub answered_by: String,
}

impl Resolution {
    /// The content it holds.
    pub(crate) fn bytes(&self) -> usize {
        let answers: usize = self
            .answers
            .iter()
            .map(|a| {
                let secret = a.secret_value.as_ref().map_or(0, |value| value.reveal().len());
                a.question_id.len() + a.option_ids.iter().map(String::len).sum::<usize>() + a.text.len() + secret
            })
            .sum();
        self.text.len() + self.selected_option.len() + answers
    }

    pub(crate) fn new(outcome: Outcome, at: SystemTime) -> Self {
        Self {
            outcome,
            at,
            turn_cancelled: false,
            selected_option: String::new(),
            text: String::new(),
            answers: Vec::new(),
            receipt_id: String::new(),
            answered_by: String::new(),
        }
    }
}

/// A request as it stands: a copy, so holding it changes nothing.
#[derive(Clone)]
pub struct Ticket {
    pub request_id: String,
    pub incarnation: String,
    pub request: Arc<Spec>,
    pub created_at: SystemTime,
    /// `None` while the request waits for its answer.
    pub resolution: Option<Resolution>,
}

impl Ticket {
    /// How it ended, or `None` while it waits.
    pub fn outcome(&self) -> Option<Outcome> {
        self.resolution.as_ref().map(|resolution| resolution.outcome)
    }

    /// The outcomes a user may answer with.
    pub fn offered(&self) -> Vec<Outcome> {
        let request = &*self.request;
        if request.relayed {
            return vec![Outcome::Answered, Outcome::Denied];
        }
        match request.kind {
            Kind::Confirm => {
                let mut offers = request.offers.clone();
                if !offers.contains(&Outcome::Denied) {
                    offers.push(Outcome::Denied);
                }
                offers
            }
            Kind::Select => vec![Outcome::AllowedOnce, Outcome::Denied],
            Kind::Question => vec![Outcome::Answered, Outcome::Cancelled],
            // Never `Started`: no answer of a client may claim that.
            Kind::Action => vec![Outcome::Denied],
        }
    }

    /// The copy without the values of secret answers.
    pub(crate) fn without_secrets(mut self) -> Self {
        if let Some(resolution) = &mut self.resolution {
            resolution.answers.iter_mut().for_each(|answer| answer.secret_value = None);
        }
        self
    }
}

/// A user's answer to a pending request.
#[derive(Clone)]
pub struct Decision {
    /// Of the request that was shown; an answer for another host start is refused.
    pub incarnation: String,
    pub request_id: String,
    pub outcome: Outcome,
    pub option_id: String,
    pub text: String,
    pub answers: Vec<Answer>,
    pub answered_by: String,
}

impl fmt::Debug for Spec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Spec").field("kind", &self.kind).field("relayed", &self.relayed).finish_non_exhaustive()
    }
}

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ticket")
            .field("request_id", &self.request_id)
            .field("kind", &self.request.kind)
            .field("outcome", &self.outcome())
            .finish_non_exhaustive()
    }
}

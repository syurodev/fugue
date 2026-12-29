//! What one vendor event normalized into. Every text in it is vendor data.

use std::fmt;
use std::time::SystemTime;

use fugue_transcript::{Item, Kind};

/// Derives a `Debug` that names the type only: its fields are vendor text.
macro_rules! opaque {
    ($($name:ident),+) => {
        $(impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), " { .. }"))
            }
        })+
    };
}

/// The stored item with its next revision.
#[derive(Clone, PartialEq)]
#[allow(missing_docs)]
pub struct Update {
    pub before: Item,
    pub after: Item,
}

/// One entry of a vendor's slash command list; the description is cleaned and may be empty.
#[derive(Clone, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
}

/// The session initialization observation.
#[derive(Clone, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub struct Init {
    /// The session says it runs on a key of the environment, the settings or a helper.
    pub on_key: bool,
    pub version: String,
    pub session_id: String,
    pub model: String,
    pub permission_mode: String,
    pub slash_commands: Vec<SlashCommand>,
    /// The process offers to take a waiting message at once.
    pub send_now: bool,
    /// The process can cancel its queued messages with a stop.
    pub cancel_queued: bool,
}

/// The live text of one assistant or reasoning item: everything streamed so far. It is content, so
/// it is shown through a redacting view and never stored.
#[derive(Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct Partial {
    pub item_id: String,
    pub kind: Kind,
    /// Drop it before the next frame is read: a kept handle makes every further delta copy the text.
    pub text: std::sync::Arc<String>,
}

/// The turn usage the vendor reports.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[allow(missing_docs)]
pub struct UsageData {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_tokens: i64,
    /// The reasoning share, already inside `output_tokens`.
    pub thought_tokens: i64,
    pub cost: f64,
}

/// How an adapter classifies a failed turn for the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub enum FailureClass {
    #[default]
    None,
    Auth,
    Quota,
    RateLimited,
}

impl FailureClass {
    /// The wire value; empty for any other failure.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Auth => "auth",
            Self::Quota => "quota",
            Self::RateLimited => "rate_limited",
        }
    }
}

/// Closes the active turn.
#[derive(Clone, PartialEq, Default)]
#[allow(missing_docs)]
pub struct TurnEnd {
    pub turn_id: String,
    /// `completed`, `failed` or `interrupted`.
    pub outcome: String,
    pub failure_code: String,
    pub failure: FailureClass,
    pub usage: UsageData,
    pub credential_expires_at: Option<SystemTime>,
    /// The vendor dropped the message of this turn: it never got it.
    pub undelivered: bool,
}

/// One quota window.
#[derive(Clone, PartialEq, Default)]
#[allow(missing_docs)]
pub struct Window {
    pub name: String,
    pub utilization: f64,
    pub resets_at: Option<SystemTime>,
    pub status: String,
    pub group: String,
    pub label: String,
}

/// The windows of one observation; `complete` marks a full reading of the account's quota.
#[derive(Clone, PartialEq, Default)]
#[allow(missing_docs)]
pub struct RateLimit {
    pub windows: Vec<Window>,
    pub complete: bool,
}

/// Whether a relayed vendor request asks for a permission or for an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum ServerRequestKind {
    Confirm,
    Question,
}

impl ServerRequestKind {
    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Confirm => "confirm",
            Self::Question => "question",
        }
    }
}

/// One selectable option of a relayed question.
#[derive(Clone, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub struct QuestionOption {
    pub key: String,
    pub label: String,
    pub description: String,
}

/// One question of a relayed request.
#[derive(Clone, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub struct QuestionItem {
    pub id: String,
    pub header: String,
    pub question: String,
    pub options: Vec<QuestionOption>,
    pub secret: bool,
    pub multi_select: bool,
}

/// One structured choice of a relayed confirmation.
#[derive(Clone, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub struct RequestOption {
    pub id: String,
    pub name: String,
    pub kind: String,
}

/// The payload of a vendor request as the vendor wrote it: what the user is approving. It is not
/// masked, so that no part of a command is hidden from them, and it never prints.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct RequestDetail(String);

impl RequestDetail {
    /// Takes the payload.
    pub fn new(text: String) -> Self {
        Self(text)
    }

    /// The payload. Call it only where it is shown to the user or digested: never for a log, an
    /// error or a record.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for RequestDetail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RequestDetail(..)")
    }
}

/// A subagent that asks: what it asks lives as long as its run, not as long as a turn.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct SubagentAsker {
    /// The vendor's id of the run.
    pub agent_id: String,
    /// The turn that started the subagent: a decision is recorded there.
    pub turn_id: String,
    /// What the run was started to do. Untrusted text, shown on the card.
    pub description: String,
}

/// Who made a request of the vendor.
#[derive(Clone, PartialEq, Eq, Default)]
pub enum Asker {
    /// The session's own agent: the request belongs to the running turn.
    #[default]
    Lead,
    /// A subagent the session knows and that still runs.
    Subagent(SubagentAsker),
    /// A run the vendor never announced, as a forked skill is: it asks as the lead does, in the
    /// lead's turn and only while that runs.
    UnknownSubagent,
    /// A subagent that ended: the user is not asked.
    EndedSubagent,
}

/// A vendor request relayed to the user and answered by the session.
#[derive(Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct ServerRequest {
    pub request_id: String,
    pub turn_id: String,
    pub item_id: String,
    pub worker_id: String,
    pub asker: Asker,
    pub method: String,
    pub kind: ServerRequestKind,
    pub summary: String,
    pub detail: RequestDetail,
    pub options: Vec<String>,
    pub option_details: Vec<RequestOption>,
    pub questions: Vec<QuestionItem>,
    pub question_options: Vec<QuestionOption>,
    pub allow_free_text: bool,
}

/// The vendor's answer to a control request the adapter sent.
#[derive(Clone, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub struct ControlResponse {
    pub request_id: String,
    pub subtype: String,
    pub error: String,
}

/// The live, never stored state of a running turn; all zero when nothing is live.
#[derive(Clone, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub struct Activity {
    pub name: String,
    pub thinking_tokens: i64,
    pub subagent_parent_item_id: String,
    pub subagent_events: u64,
    /// Subagents still running detached from the turn; it survives the turn's end.
    pub background_agents: u64,
}

/// The count of nested events under one subagent item.
#[derive(Clone, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub struct SubagentObservation {
    pub parent_item_id: String,
    pub events: u64,
}

/// What became of a message sent into a running turn, as the vendor says it.
#[derive(Clone, PartialEq, Eq)]
pub struct SteerReport {
    /// What [`crate::Session::steer`] named the message.
    pub token: String,
    /// The turn the vendor took it in; `None` when it never will.
    pub taken: Option<String>,
}

opaque!(SteerReport);
opaque!(Update, SlashCommand, Init, Partial, TurnEnd, Window, RateLimit, QuestionOption, QuestionItem, RequestOption);
opaque!(ServerRequest, ControlResponse, Activity, SubagentObservation, SubagentAsker, Asker);

/// Everything one vendor event normalized into.
#[derive(Clone, PartialEq, Default)]
#[allow(missing_docs)]
pub struct Observation {
    pub init: Option<Init>,
    /// The command list that took the place of the one `init` reported.
    pub commands: Option<Vec<SlashCommand>>,
    pub records: Vec<Item>,
    pub updates: Vec<Update>,
    pub partial: Option<Partial>,
    pub turn_end: Option<TurnEnd>,
    /// A turn the vendor began by itself, told once, as soon as it is known. `Session::interrupt` takes its id.
    pub own_turn: Option<String>,
    pub quota: Option<RateLimit>,
    pub server_request: Option<ServerRequest>,
    pub control_response: Option<ControlResponse>,
    /// The vendor took or dropped a steered message.
    pub steer: Option<SteerReport>,
    /// A server request the vendor withdrew itself.
    pub cancelled_request_id: String,
    /// Subagents whose run ended, by the vendor's id: what they asked is void.
    pub ended_agents: Vec<String>,
    /// A permission mode the vendor reported as in effect.
    pub permission_mode: String,
    /// A sanitised session title; empty means no change.
    pub title: String,
    /// Set only when the activity changed.
    pub activity: Option<Activity>,
    /// The vendor reported its own sign-in failing.
    pub auth_failed: bool,
    /// Events seen with a parent tool use id.
    pub nested: u64,
    pub subagent: Option<SubagentObservation>,
    /// Lines for the host's log about what the adapter does not show or keep: fixed words and bounded identifiers,
    /// never text.
    pub diagnostics: Vec<String>,
}

impl fmt::Debug for Observation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Observation")
            .field("records", &self.records.len())
            .field("updates", &self.updates.len())
            .field("turn_end", &self.turn_end.is_some())
            .field("server_request", &self.server_request.is_some())
            .finish_non_exhaustive()
    }
}

impl Observation {
    /// The failure the observation tells the account about.
    pub fn account_failure(&self) -> FailureClass {
        if self.auth_failed {
            return FailureClass::Auth;
        }
        self.turn_end.as_ref().map_or(FailureClass::None, |end| end.failure)
    }
}

/// The label of the first `unsupported_event` notice in `items`.
pub fn unsupported_notice_label(items: &[Item]) -> Option<&str> {
    use fugue_transcript::{Content, Metadata};
    items.iter().find_map(|item| {
        let Some(Metadata::Notice(meta)) = &item.metadata else { return None };
        if meta.code != "unsupported_event" {
            return None;
        }
        match &item.content {
            Some(Content::Notice(content)) if !content.text.is_empty() => Some(content.text.as_str()),
            _ => Some(item.raw_ref.as_str()),
        }
    })
}

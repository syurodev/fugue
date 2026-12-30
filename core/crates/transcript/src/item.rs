//! The vendor-neutral transcript item: identity, metadata (stored as it is) and content (protected).

use std::time::SystemTime;

use fugue_platform::errcode::{Code, Error};

use crate::text::opaque_debug;

macro_rules! kinds {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        /// What a transcript item is. A kind this build does not know is [`Kind::Unknown`].
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
        pub enum Kind {
            $(#[doc = $name] $variant,)+
            /// Any other value.
            #[default]
            Unknown,
        }

        impl Kind {
            /// The wire value; empty for an unknown kind.
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $name,)+ Self::Unknown => "" }
            }

            /// The kind of a wire value.
            pub fn parse(value: &str) -> Self {
                match value { $($name => Self::$variant,)+ _ => Self::Unknown }
            }
        }
    };
}

kinds!(
    UserMessage => "user_message",
    AssistantMessage => "assistant_message",
    Reasoning => "reasoning",
    ToolCall => "tool_call",
    FileChange => "file_change",
    Approval => "approval",
    Plan => "plan",
    Subagent => "subagent",
    Command => "command",
    TeamProposal => "team_proposal",
    TaskLink => "task_link",
    Usage => "usage",
    Quota => "quota",
    Notice => "notice",
    TurnDiff => "turn_diff",
);

/// Declares plain data structs that a test reads from the Go vectors.
macro_rules! records {
    ($($(#[$meta:meta])* $name:ident { $($(#[$field_meta:meta])* $field:ident: $type:ty),* $(,)? })+) => {
        $(
            $(#[$meta])*
            #[cfg_attr(test, derive(serde::Deserialize))]
            #[cfg_attr(test, serde(default))]
            #[derive(Clone, PartialEq, Default)]
            #[allow(missing_docs)]
            pub struct $name { $($(#[$field_meta])* pub $field: $type),* }
        )+
    };
}
pub(crate) use records;

records! {
    /// Who wrote a user message; `status` is empty, [`MESSAGE_WAITING`], [`MESSAGE_NOT_DELIVERED`] or
    /// [`MESSAGE_DELIVERY_UNKNOWN`].
    UserMessageMetadata { origin: String, status: String }
    /// `attachments` are the names of the files sent with the message, which the Go host also reads; `files` says
    /// more of each, in the same order.
    UserMessageContent { text: String, attachments: Vec<String>, files: Vec<MessageFile> }
    /// One file of a message. `pieces` are the sealed payloads that hold its bytes, in order; none when they
    /// were not kept. `image_id` names a readable image to the tool that looks at it; it is a digest of the
    /// bytes and so lives in sealed content alone.
    /// `path` is set for a file or folder sent by its path, which has no pieces.
    MessageFile { name: String, media_type: String, size: i64, pieces: Vec<String>, image_id: String, path: String }
    /// `task_id` links a subagent's child item to its subagent item, here and below.
    /// `cut_off`: the answer ended before it was finished, here and on a thought.
    AssistantMessageMetadata { model_id: String, task_id: String, cut_off: bool }
    AssistantMessageContent { text: String }
    ReasoningMetadata { status: String, task_id: String, cut_off: bool }
    ReasoningContent { text: String }
    /// `duration` is in nanoseconds; `resumes` is the ended subagent item this call brought back.
    ToolCallMetadata {
        tool_name: String,
        status: String,
        exit_code: Option<i64>,
        duration: i64,
        worker_id: String,
        task_id: String,
        resumes: String,
    }
    ToolCallContent { title: String, input: String, output: String }
    FileChangeMetadata { change: String, added: i64, removed: i64, task_id: String }
    FileChangeContent { path: String, old_path: String, diff: String }
    ApprovalMetadata { request_type: String, decision: String, decider: String, receipt: String }
    ApprovalContent { request: String }
    PlanMetadata { steps: i64, current: i64 }
    PlanContent { steps: Vec<String> }
    /// `task_id` is the vendor's background-task id; `duration` is in nanoseconds. `report_sent` is the call a run
    /// sent its report by as a message of its own; empty when it did not.
    SubagentMetadata {
        status: String,
        task_id: String,
        tool_name: String,
        steps: i64,
        duration: i64,
        background: bool,
        model_id: String,
        report_sent: String,
    }
    /// `prompt` is what the subagent was told to do; an item stored before it was kept has none.
    SubagentContent { name: String, description: String, result: String, prompt: String }
    CommandMetadata { source: String }
    CommandContent { name: String, args: Vec<String> }
    TeamProposalMetadata { proposal_id: String, agents: i64, decision: String }
    TeamProposalContent { plan: String }
    TaskLinkMetadata { task_id: String, agent_id: String, status: String }
    TaskLinkContent { summary: String }
    UsageMetadata { input_tokens: i64, output_tokens: i64, cache_tokens: i64, cost: f64 }
    UsageContent {}
    QuotaMetadata {
        account_id: String,
        window: String,
        used: f64,
        #[cfg_attr(test, serde(deserialize_with = "crate::tests::go_time"))]
        resets_at: Option<SystemTime>,
    }
    QuotaContent {}
    /// The counts belong to a possible-secret notice; none of them carries content.
    /// `run` is the subagent item a report or a message came from; empty when it is not known.
    NoticeMetadata { level: String, code: String, findings: i64, files: i64, scan_incomplete: bool, run: String }
    /// `link` is an untrusted https address; a client opens it only after its own check. `sender` names the agent a
    /// report or a message came from, in its own words.
    NoticeContent { text: String, hook: String, event: String, outcome: String, exit_code: Option<i64>, link: String, sender: String }
    /// Both counts are -1 for a binary file.
    TurnDiffFile { path: String, change: String, added: i64, removed: i64 }
    TurnDiffMetadata {
        status: String,
        files_added: i64,
        files_modified: i64,
        files_deleted: i64,
        files_renamed: i64,
        lines_added: i64,
        lines_removed: i64,
        overlapped: bool,
    }
    TurnDiffContent { files: Vec<TurnDiffFile>, skipped: i64 }
}

macro_rules! unions {
    ($($variant:ident($metadata:ty, $content:ty)),+ $(,)?) => {
        /// The metadata of one item, by kind.
        #[derive(Debug, Clone, PartialEq)]
        #[allow(missing_docs)]
        pub enum Metadata { $($variant($metadata),)+ }

        /// The protected content of one item, by kind. Its `Debug` names the type only.
        #[derive(Debug, Clone, PartialEq)]
        #[allow(missing_docs)]
        pub enum Content { $($variant($content),)+ }

        impl Metadata {
            /// The kind this metadata belongs to.
            pub const fn kind(&self) -> Kind {
                match self { $(Self::$variant(_) => Kind::$variant,)+ }
            }
        }

        impl Content {
            /// The kind this content belongs to.
            pub const fn kind(&self) -> Kind {
                match self { $(Self::$variant(_) => Kind::$variant,)+ }
            }
        }

        opaque_debug!($($content),+);
    };
}

unions!(
    UserMessage(UserMessageMetadata, UserMessageContent),
    AssistantMessage(AssistantMessageMetadata, AssistantMessageContent),
    Reasoning(ReasoningMetadata, ReasoningContent),
    ToolCall(ToolCallMetadata, ToolCallContent),
    FileChange(FileChangeMetadata, FileChangeContent),
    Approval(ApprovalMetadata, ApprovalContent),
    Plan(PlanMetadata, PlanContent),
    Subagent(SubagentMetadata, SubagentContent),
    Command(CommandMetadata, CommandContent),
    TeamProposal(TeamProposalMetadata, TeamProposalContent),
    TaskLink(TaskLinkMetadata, TaskLinkContent),
    Usage(UsageMetadata, UsageContent),
    Quota(QuotaMetadata, QuotaContent),
    Notice(NoticeMetadata, NoticeContent),
    TurnDiff(TurnDiffMetadata, TurnDiffContent),
);

opaque_debug!(TurnDiffFile, MessageFile);

/// `derive(Debug)` for the metadata records, which carry no content.
macro_rules! plain_debug {
    ($($name:ident { $($field:ident),* })+) => {
        $(impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($name))$(.field(stringify!($field), &self.$field))*.finish()
            }
        })+
    };
}

plain_debug!(
    UserMessageMetadata { origin, status }
    AssistantMessageMetadata { model_id, task_id, cut_off }
    ReasoningMetadata { status, task_id, cut_off }
    ToolCallMetadata { tool_name, status, exit_code, duration, worker_id, task_id, resumes }
    FileChangeMetadata { change, added, removed, task_id }
    ApprovalMetadata { request_type, decision, decider }
    PlanMetadata { steps, current }
    SubagentMetadata { status, task_id, tool_name, steps, duration, background, model_id, report_sent }
    CommandMetadata { source }
    TeamProposalMetadata { proposal_id, agents, decision }
    TaskLinkMetadata { task_id, agent_id, status }
    UsageMetadata { input_tokens, output_tokens, cache_tokens, cost }
    QuotaMetadata { account_id, window, used, resets_at }
    NoticeMetadata { level, code, findings, files, scan_incomplete, run }
    TurnDiffMetadata { status, files_added, files_modified, files_deleted, files_renamed, lines_added, lines_removed, overlapped }
);

/// The notice code of the end-of-turn secret scan.
pub const NOTICE_POSSIBLE_SECRET: &str = "possible_secret";
/// The notice code of the report a subagent handed back: text of the subagent, never of the user.
pub const NOTICE_SUBAGENT_REPORT: &str = "subagent_report";
/// The notice code of a message an agent sent to the session: text of the agent, never of the user.
pub const NOTICE_AGENT_MESSAGE: &str = "agent_message";
/// The notice code of a report that was not kept: the vault was locked. Such a notice holds no text.
pub const NOTICE_SUBAGENT_REPORT_LOST: &str = "subagent_report_lost";
/// The notice code of an agent's message that was not kept, for the same reason.
pub const NOTICE_AGENT_MESSAGE_LOST: &str = "agent_message_lost";
/// The notice code of a vendor hook run.
pub const NOTICE_HOOK: &str = "hook";
/// The outcome of a hook that started and never answered.
pub const HOOK_OUTCOME_UNKNOWN: &str = "unknown";
/// A turn diff with every file.
pub const TURN_DIFF_COMPLETE: &str = "complete";
/// A turn diff that left files out.
pub const TURN_DIFF_PARTIAL: &str = "partial";
/// A turn diff that could not be taken.
pub const TURN_DIFF_UNAVAILABLE: &str = "unavailable";
/// A turn diff whose snapshot is gone.
pub const TURN_DIFF_EXPIRED: &str = "expired";

/// Stable identity, metadata and protected content.
#[derive(Debug, Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct Item {
    pub id: String,
    pub session_id: String,
    pub turn_id: String,
    pub kind: Kind,
    pub seq: u64,
    pub revision: u64,
    pub created_at: Option<SystemTime>,
    pub updated_at: Option<SystemTime>,
    pub raw_ref: String,
    pub content_truncated: bool,
    pub raw_truncated: bool,
    pub content_original_size: i64,
    pub raw_original_size: i64,
    pub metadata: Option<Metadata>,
    pub content: Option<Content>,
}

/// The stored status of an answer or a thought that was cut off.
pub const MESSAGE_CUT_OFF: &str = "cut_off";
/// A message steered into a turn that the vendor has not taken yet.
pub const MESSAGE_WAITING: &str = "awaiting_vendor";
/// A steered message the vendor cancelled or refused: it never takes it.
pub const MESSAGE_NOT_DELIVERED: &str = "not_delivered";
/// A steered message whose process ended, or cannot be ended, before it said what became of it.
pub const MESSAGE_DELIVERY_UNKNOWN: &str = "delivery_unknown";

fn one_of(value: &str, choices: &[&str]) -> bool {
    choices.contains(&value)
}

fn valid_metadata(metadata: &Metadata) -> bool {
    match metadata {
        Metadata::UserMessage(v) => {
            let statuses = ["", MESSAGE_WAITING, MESSAGE_NOT_DELIVERED, MESSAGE_DELIVERY_UNKNOWN];
            one_of(&v.origin, &["user", "lead", "fugue"]) && one_of(&v.status, &statuses)
        }
        Metadata::AssistantMessage(_) | Metadata::Plan(_) | Metadata::Usage(_) | Metadata::Quota(_) => true,
        Metadata::Reasoning(v) => one_of(&v.status, &["plain", "summary", "redacted"]),
        Metadata::ToolCall(v) => one_of(&v.status, &["pending", "running", "succeeded", "failed", "denied", "unknown"]),
        Metadata::FileChange(v) => one_of(&v.change, &["add", "modify", "delete", "rename"]),
        Metadata::Approval(v) => v.decider.is_empty() || one_of(&v.decider, &["user", "policy", "lead"]),
        Metadata::Subagent(v) => one_of(&v.status, &["pending", "running", "succeeded", "failed", "cancelled", "unknown"]),
        Metadata::Command(v) => one_of(&v.source, &["vendor", "fugue"]),
        Metadata::TeamProposal(v) => one_of(&v.decision, &["pending", "approved", "approved_edited", "solo", "rejected"]),
        Metadata::TaskLink(v) => one_of(
            &v.status,
            &[
                "queued",
                "starting",
                "running",
                "asking",
                "checking",
                "review",
                "integrating",
                "done",
                "failed",
                "stopped",
                "cancelled",
                "unknown",
            ],
        ),
        Metadata::Notice(v) => one_of(&v.level, &["info", "warning", "error"]) && v.findings >= 0 && v.files >= 0,
        Metadata::TurnDiff(v) => one_of(&v.status, &[TURN_DIFF_COMPLETE, TURN_DIFF_PARTIAL, TURN_DIFF_UNAVAILABLE, TURN_DIFF_EXPIRED]),
    }
}

fn invalid(message: &'static str) -> Error {
    Error::new(Code::InvalidArgument, message)
}

impl Item {
    /// An unrecognised event, retained as a notice.
    pub fn unsupported_event(id: &str, session_id: &str, turn_id: &str, raw_ref: &str) -> Self {
        Self {
            id: id.into(),
            session_id: session_id.into(),
            turn_id: turn_id.into(),
            kind: Kind::Notice,
            raw_ref: raw_ref.into(),
            metadata: Some(Metadata::Notice(NoticeMetadata {
                level: "info".into(),
                code: "unsupported_event".into(),
                ..NoticeMetadata::default()
            })),
            content: Some(Content::Notice(NoticeContent::default())),
            ..Self::default()
        }
    }

    /// Refuses unknown kinds and invalid metadata.
    pub fn validate(&self) -> Result<(), Error> {
        let metadata_fits = self.metadata.as_ref().is_some_and(|m| m.kind() == self.kind && valid_metadata(m));
        let content_fits = self.content.as_ref().is_none_or(|c| c.kind() == self.kind);
        let common = !self.id.is_empty()
            && !self.session_id.is_empty()
            && self.content_original_size >= 0
            && self.raw_original_size >= 0
            && self.content_truncated == (self.content_original_size > 0)
            && self.raw_truncated == (self.raw_original_size > 0);
        if metadata_fits && content_fits && common {
            Ok(())
        } else {
            Err(invalid("invalid transcript kind or metadata"))
        }
    }
}

/// Checks that `next` is the same item as `old` with a later revision, and valid.
pub fn validate_update(old: &Item, next: &Item) -> Result<(), Error> {
    let same = old.id == next.id && old.kind == next.kind && old.session_id == next.session_id && old.turn_id == next.turn_id;
    if !same || next.revision <= old.revision {
        return Err(invalid("invalid transcript update"));
    }
    next.validate()
}

impl Item {
    /// Keeps of an agent's report or message only that there was one, for a locked vault: its sender and text go.
    /// `false` for any other item, which is left as it is.
    pub fn forget_agent_text(&mut self) -> bool {
        let Some(Metadata::Notice(meta)) = &mut self.metadata else { return false };
        let lost = match meta.code.as_str() {
            NOTICE_SUBAGENT_REPORT | NOTICE_SUBAGENT_REPORT_LOST => NOTICE_SUBAGENT_REPORT_LOST,
            NOTICE_AGENT_MESSAGE | NOTICE_AGENT_MESSAGE_LOST => NOTICE_AGENT_MESSAGE_LOST,
            _ => return false,
        };
        lost.clone_into(&mut meta.code);
        self.content = None;
        true
    }
}

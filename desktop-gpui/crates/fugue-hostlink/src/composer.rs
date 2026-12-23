//! The composer over the Host API (FUG-413): the plain values the UI receives from `ComposerService`
//! (`GetDraftComposer`; `GetComposerState` is in `composer_session.rs`), the prompt cap, and the typed calls of
//! `VendorService` that start a session, send, steer, queue a prompt, interrupt and cancel queued ones. The switches of a
//! running session (mode, model, effort) are in `composer_switch.rs`.
//!
//! The host decides what the composer may do (FUG-396, FUG-402); nothing here derives a rule. A prompt is the user's
//! own text: it is capped before a request is built, it is never logged, and `SendRequest` and `SteerRequest` have
//! no generated `Debug` (see `build.rs`).

use super::client::HostClient;
use super::composer_session::SessionComposer;
use super::error::LinkError;
use super::methods::{
    BACKGROUND_SESSION_TASK_RPC, CANCEL_QUEUED_PROMPTS_RPC, CANCEL_SESSION_QUEUED_RPC, CLOSE_SESSION_RPC, GET_COMPOSER_STATE_RPC,
    GET_DRAFT_COMPOSER_RPC, INTERRUPT_RPC, QUEUE_PROMPT_RPC, RESUME_SESSION_RPC, SEND_RPC, START_SESSION_RPC, STEER_RPC,
    STOP_SESSION_TASK_RPC,
};
use super::pb::vendors as pb;
use super::session_tree::VendorKind;

/// The longest prompt this client sends, in bytes. The host accepts up to 25 MiB for a turn with attachments; this
/// client sends text only, and a 256 KiB prompt is already far past what a vendor takes in a turn. A longer one is
/// refused before a request is built, never cut.
pub const MAX_PROMPT_BYTES: usize = 256 * 1024;

macro_rules! prompt_debug {
    ($ty:ty, $name:literal) => {
        impl std::fmt::Debug for $ty {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct($name)
                    .field("command_id", &self.command_id)
                    .field("session_id", &self.session_id)
                    .field("text_bytes", &self.text.len())
                    .finish_non_exhaustive()
            }
        }
    };
}
prompt_debug!(pb::SendRequest, "SendRequest");
prompt_debug!(pb::SteerRequest, "SteerRequest");
prompt_debug!(pb::QueuePromptRequest, "QueuePromptRequest");

pub(crate) fn vendor_pb(kind: VendorKind) -> pb::Vendor {
    match kind {
        VendorKind::Claude => pb::Vendor::Claude,
        VendorKind::Codex => pb::Vendor::Codex,
        VendorKind::Agy => pb::Vendor::Agy,
        VendorKind::Other => pb::Vendor::Unspecified,
    }
}

/// What a draft starts a session with. Empty model and effort mean the vendor's default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub vendor: Option<VendorKind>,
    pub model: String,
    pub effort: String,
    pub permission_mode: String,
    pub workspace_id: String,
    pub root_name: String,
}

impl Choice {
    fn from_pb(c: Option<pb::DraftChoice>) -> Self {
        let c = c.unwrap_or_default();
        let vendor = match c.vendor() {
            pb::Vendor::Unspecified => None,
            other => Some(other.into()),
        };
        Self {
            vendor,
            model: c.model,
            effort: c.effort,
            permission_mode: c.permission_mode,
            workspace_id: c.workspace_id,
            root_name: c.root_name,
        }
    }

    fn into_pb(self) -> pb::DraftChoice {
        pb::DraftChoice {
            vendor: vendor_pb(self.vendor.unwrap_or(VendorKind::Other)) as i32,
            model: self.model,
            effort: self.effort,
            permission_mode: self.permission_mode,
            workspace_id: self.workspace_id,
            root_name: self.root_name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRow {
    pub is_default: bool,
    pub id: String,
    pub label: String,
    pub sub: String,
    pub checked: bool,
}

impl From<pb::ModelMenuRow> for ModelRow {
    fn from(r: pb::ModelMenuRow) -> Self {
        Self { is_default: r.is_default, id: r.id, label: r.label, sub: r.sub, checked: r.checked }
    }
}

/// One vendor's part of the model menu. A `reason` dims the group ("Could not check", "Not installed"): nothing in it
/// can be picked. `loading` means a listing runs and the draft is read again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelGroup {
    pub vendor: VendorKind,
    pub title: String,
    pub reason: String,
    pub rows: Vec<ModelRow>,
    pub more: Vec<ModelRow>,
    pub loading: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Level {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mode {
    pub id: String,
    pub label: String,
    pub auto_approves: bool,
}

impl From<pb::PermissionMode> for Mode {
    fn from(m: pb::PermissionMode) -> Self {
        Self { id: m.id, label: m.label, auto_approves: m.auto_approves }
    }
}

/// What the permission chip shows, as the host words it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModeChip {
    pub label: String,
    pub auto_approves: bool,
    pub pending: bool,
    pub read_only: bool,
}

impl From<Option<pb::PermissionChip>> for ModeChip {
    fn from(c: Option<pb::PermissionChip>) -> Self {
        let c = c.unwrap_or_default();
        Self { label: c.label, auto_approves: c.auto_approves, pending: c.pending, read_only: c.read_only }
    }
}

/// What the effort control of an open session shows, as the host words it (FUG-578).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EffortChip {
    pub label: String,
    /// A level the vendor has not taken yet.
    pub pending: bool,
    /// The vendor, or the stopped session, takes no change.
    pub read_only: bool,
    pub tooltip: String,
}

impl From<Option<pb::EffortChip>> for EffortChip {
    fn from(c: Option<pb::EffortChip>) -> Self {
        let c = c.unwrap_or_default();
        Self { label: c.label, pending: c.pending, read_only: c.read_only, tooltip: c.tooltip }
    }
}

/// The new-session composer as the host computed it for one choice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    /// What the other fields were computed for.
    pub choice: Choice,
    pub send_blocked: bool,
    pub send_hint: String,
    pub groups: Vec<ModelGroup>,
    /// Up to five models of the choice's vendor the workspace used most recently, newest first.
    pub recent_models: Vec<String>,
    pub chip_model: String,
    pub chip_effort: String,
    pub effort_supported: bool,
    pub effort_options: Vec<Level>,
    /// Set when the choice's effort is not offered by its model: the client resets it to Auto and says so.
    pub effort_reset_note: String,
    pub modes: Vec<Mode>,
    pub mode_chip: ModeChip,
    /// The workspace the draft starts in and the folder it would run in; `folder_name` is empty when the user must pick
    /// one of `usable_roots` (`send_hint` says so).
    pub workspace_name: String,
    pub folder_name: String,
    pub usable_roots: Vec<String>,
}

impl From<pb::GetDraftComposerResponse> for Draft {
    fn from(r: pb::GetDraftComposerResponse) -> Self {
        let group = |g: pb::ModelMenuGroup| ModelGroup {
            vendor: g.vendor().into(),
            title: g.title,
            reason: g.reason,
            rows: g.rows.into_iter().map(Into::into).collect(),
            more: g.more.into_iter().map(Into::into).collect(),
            loading: g.loading,
        };
        Self {
            // The host computes against `choice`; fall back to the defaults it also sends.
            choice: Choice::from_pb(r.choice.or(r.defaults)),
            send_blocked: r.send_blocked,
            send_hint: r.send_hint,
            groups: r.groups.into_iter().map(group).collect(),
            recent_models: r.recent_models,
            chip_model: r.chip_model,
            chip_effort: r.chip_effort,
            effort_supported: r.effort_supported,
            effort_options: r.effort_options.into_iter().map(|e| Level { id: e.id, label: e.label }).collect(),
            effort_reset_note: r.effort_reset_note,
            modes: r.permission_options.into_iter().map(Into::into).collect(),
            mode_chip: r.permission_chip.into(),
            workspace_name: r.workspace_name,
            folder_name: r.folder_name,
            usable_roots: r.usable_root_names,
        }
    }
}

impl Draft {
    /// A listing runs for some vendor: the host says to ask again.
    pub fn loading(&self) -> bool {
        self.groups.iter().any(|g| g.loading)
    }
}

/// A new session's start: what the host needs, no path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartSpec {
    pub vendor: Option<VendorKind>,
    pub workspace_id: String,
    pub root_name: String,
    pub model: String,
    pub effort: String,
    pub permission_mode: String,
}

/// True when a prompt may be sent: not empty after trimming and within the cap.
pub fn prompt_fits(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= MAX_PROMPT_BYTES
}

/// The vendor a start names; a draft without one, or one the app does not know, starts nothing.
pub(crate) fn start_vendor(vendor: Option<VendorKind>) -> Result<VendorKind, LinkError> {
    match vendor {
        Some(vendor) if vendor != VendorKind::Other => Ok(vendor),
        _ => Err(LinkError::Protocol("a start needs a vendor")),
    }
}

fn oversize() -> LinkError {
    LinkError::RequestTooLarge("a prompt".into())
}

impl HostClient {
    pub async fn composer_state(&self, session_id: &str) -> Result<SessionComposer, LinkError> {
        let request = pb::GetComposerStateRequest { session_id: session_id.to_owned(), vendor_exit_code: None };
        Ok(self.unary(&GET_COMPOSER_STATE_RPC, &request).await?.into())
    }

    /// The draft for a workspace. `choice` is `None` for the defaults.
    pub async fn draft(&self, workspace_id: &str, choice: Option<Choice>) -> Result<Draft, LinkError> {
        let request = pb::GetDraftComposerRequest {
            workspace_id: workspace_id.to_owned(),
            choice: choice.map(Choice::into_pb),
            query: String::new(),
        };
        Ok(self.unary(&GET_DRAFT_COMPOSER_RPC, &request).await?.into())
    }

    /// Starts a session and returns its id. The first prompt is a `send` after it.
    pub async fn start_session(&self, command_id: &str, spec: StartSpec) -> Result<String, LinkError> {
        // A draft the host gave no vendor for starts nothing: no vendor is guessed.
        let vendor = start_vendor(spec.vendor)?;
        let request = pb::StartSessionRequest {
            command_id: command_id.to_owned(),
            vendor: vendor_pb(vendor) as i32,
            workspace_id: spec.workspace_id,
            root_name: spec.root_name,
            profile: Some(pb::SessionProfile {
                model: spec.model,
                effort: spec.effort,
                resume_session_id: String::new(),
                permission_mode: spec.permission_mode,
            }),
        };
        let response = self.unary(&START_SESSION_RPC, &request).await?;
        response.session.map(|s| s.session_id).filter(|id| !id.is_empty()).ok_or(LinkError::Protocol("a started session had no id"))
    }

    pub async fn send(&self, command_id: &str, session_id: &str, text: String) -> Result<(), LinkError> {
        if !prompt_fits(&text) {
            return Err(oversize());
        }
        let request =
            pb::SendRequest { command_id: command_id.to_owned(), session_id: session_id.to_owned(), text, attachments: Vec::new() };
        self.unary(&SEND_RPC, &request).await.map(drop)
    }

    pub async fn steer(&self, command_id: &str, session_id: &str, text: String) -> Result<(), LinkError> {
        if !prompt_fits(&text) {
            return Err(oversize());
        }
        let request =
            pb::SteerRequest { command_id: command_id.to_owned(), session_id: session_id.to_owned(), text, attachments: Vec::new() };
        self.unary(&STEER_RPC, &request).await.map(drop)
    }

    /// Holds a prompt on the host while the turn runs (the host said Enter queues).
    pub async fn queue_prompt(&self, command_id: &str, session_id: &str, text: String) -> Result<(), LinkError> {
        if !prompt_fits(&text) {
            return Err(oversize());
        }
        let request =
            pb::QueuePromptRequest { command_id: command_id.to_owned(), session_id: session_id.to_owned(), text, attachments: Vec::new() };
        self.unary(&QUEUE_PROMPT_RPC, &request).await.map(drop)
    }

    /// Drops one held prompt, or every one when `prompt_id` is empty. The answer is the host's line for the user when
    /// nothing was dropped (the prompt had been sent already), empty otherwise.
    pub async fn cancel_queued_prompts(&self, command_id: &str, session_id: &str, prompt_id: &str) -> Result<String, LinkError> {
        let request = pb::CancelQueuedPromptsRequest {
            command_id: command_id.to_owned(),
            session_id: session_id.to_owned(),
            prompt_id: prompt_id.to_owned(),
        };
        self.unary(&CANCEL_QUEUED_PROMPTS_RPC, &request).await.map(|r| r.message)
    }

    pub async fn interrupt(&self, command_id: &str, session_id: &str) -> Result<(), LinkError> {
        let request = pb::InterruptRequest { command_id: command_id.to_owned(), session_id: session_id.to_owned() };
        self.unary(&INTERRUPT_RPC, &request).await.map(drop)
    }

    pub async fn background_session_task(&self, command_id: &str, session_id: &str, tool_use_id: &str) -> Result<bool, LinkError> {
        let request = pb::BackgroundSessionTaskRequest {
            command_id: command_id.to_owned(),
            session_id: session_id.to_owned(),
            tool_use_id: tool_use_id.to_owned(),
        };
        self.unary(&BACKGROUND_SESSION_TASK_RPC, &request).await.map(|r| r.background)
    }

    pub async fn stop_session_task(&self, command_id: &str, session_id: &str, task_id: &str) -> Result<(), LinkError> {
        let request = pb::StopSessionTaskRequest {
            command_id: command_id.to_owned(),
            session_id: session_id.to_owned(),
            task_id: task_id.to_owned(),
        };
        self.unary(&STOP_SESSION_TASK_RPC, &request).await.map(drop)
    }

    /// Resumes a stopped session on its stored handle. Only the ids go: the host binds the session to the workspace and
    /// root it was created in.
    pub async fn resume_session(&self, command_id: &str, session_id: &str) -> Result<(), LinkError> {
        let request = pb::ResumeSessionRequest {
            command_id: command_id.to_owned(),
            session_id: session_id.to_owned(),
            workspace_id: String::new(),
            root_name: String::new(),
            profile: None,
        };
        self.unary(&RESUME_SESSION_RPC, &request).await.map(drop)
    }

    /// Closes a session. Its transcript stays: the session is only stopped, and is listed as closed.
    pub async fn close_session(&self, command_id: &str, session_id: &str) -> Result<(), LinkError> {
        let request = pb::CloseSessionRequest { command_id: command_id.to_owned(), session_id: session_id.to_owned() };
        self.unary(&CLOSE_SESSION_RPC, &request).await.map(drop)
    }

    pub async fn cancel_queued(&self, command_id: &str, session_id: &str) -> Result<(), LinkError> {
        let request = pb::CancelSessionQueuedRequest { command_id: command_id.to_owned(), session_id: session_id.to_owned() };
        self.unary(&CANCEL_SESSION_QUEUED_RPC, &request).await.map(drop)
    }
}

#[cfg(test)]
#[path = "composer_tests.rs"]
mod tests;

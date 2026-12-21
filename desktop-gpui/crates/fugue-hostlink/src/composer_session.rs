//! What the composer of an open session may do, as `GetComposerState` says it (FUG-413, FUG-414): the host's Enter action and
//! blocked reason, the session's facts (state, activity, model, vendor, workspace, mode), the permission modes and the
//! prompt queue the host holds. Nothing here derives a rule: the values are drawn as they come.

use super::composer::{Mode, ModeChip};
use super::pb::vendors as pb;
use super::session_tree::VendorKind;

/// What Enter does now, as the host decides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Enter {
    Send,
    /// The running turn takes the text.
    Steer,
    /// The host holds the prompt and sends it when the turn ends.
    Queue,
    /// Nothing is sent; `SessionComposer::blocked_reason` says why. Also what an action this client does not know reads as.
    #[default]
    Blocked,
}

impl From<pb::ComposerAction> for Enter {
    fn from(a: pb::ComposerAction) -> Self {
        match a {
            pb::ComposerAction::Send => Self::Send,
            pb::ComposerAction::Steer => Self::Steer,
            pb::ComposerAction::Queue => Self::Queue,
            pb::ComposerAction::Blocked | pb::ComposerAction::Unspecified => Self::Blocked,
        }
    }
}

/// One prompt the host holds for a session while its turn runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedPrompt {
    pub id: String,
    /// The host's one-line label of the prompt (collapsed, cut), never the whole text.
    pub preview: String,
}

/// The open session's facts the composer reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionInfo {
    pub vendor: Option<VendorKind>,
    /// `ready`, `running`, `awaiting_approval`, `waiting`, `detached`, `closed`... the host's words.
    pub state: String,
    /// `queued` while the vendor holds the prompt before it starts; empty when no turn runs.
    pub activity: String,
    pub model: String,
    pub workspace_id: String,
    pub permission_mode: String,
    /// The host's wording of `activity` for the live line ("Requesting…"); empty when no turn runs.
    pub activity_label: String,
    /// The host's wording of the running turn's thinking tokens ("1,234 thinking tokens"); empty while there are none.
    pub thinking_tokens_label: String,
}

impl From<pb::ComposerSession> for SessionInfo {
    fn from(s: pb::ComposerSession) -> Self {
        let vendor = match s.vendor() {
            pb::Vendor::Unspecified => None,
            other => Some(other.into()),
        };
        Self {
            vendor,
            state: s.state,
            activity: s.activity,
            model: s.model,
            workspace_id: s.workspace_id,
            permission_mode: s.permission_mode,
            activity_label: s.activity_label,
            thinking_tokens_label: s.activity_thinking_tokens_label,
        }
    }
}

/// What the composer of an open session may do, from `GetComposerState`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionComposer {
    /// The session's process is gone.
    pub stopped: bool,
    /// Send on a stopped session resumes it.
    pub send_resumes: bool,
    /// The line above a composer that cannot send; empty when it can.
    pub locked_text: String,
    pub modes: Vec<Mode>,
    pub mode_chip: ModeChip,
    pub enter: Enter,
    /// The host's sentence for a blocked Enter; empty otherwise.
    pub blocked_reason: String,
    pub session: SessionInfo,
    /// The prompts the host holds, oldest first, and the most it holds.
    pub queue: Vec<QueuedPrompt>,
    pub queue_max: u32,
    /// The host's line about prompts it dropped without sending; empty when there is none.
    pub queue_notice: String,
}

impl From<pb::GetComposerStateResponse> for SessionComposer {
    fn from(r: pb::GetComposerStateResponse) -> Self {
        let enter = r.enter_action().into();
        Self {
            stopped: r.stopped,
            send_resumes: r.send_resumes,
            locked_text: r.banner.map(|b| b.locked_text).unwrap_or_default(),
            modes: r.permission_options.into_iter().map(Into::into).collect(),
            mode_chip: r.permission_chip.into(),
            enter,
            blocked_reason: r.blocked_reason,
            session: r.session.map(Into::into).unwrap_or_default(),
            queue: r.queue.into_iter().map(|q| QueuedPrompt { id: q.id, preview: q.preview }).collect(),
            queue_max: u32::try_from(r.queue_max).unwrap_or_default(),
            queue_notice: r.queue_notice,
        }
    }
}

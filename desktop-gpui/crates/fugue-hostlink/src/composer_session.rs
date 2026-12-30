//! What the composer of an open session may do, as `GetComposerState` says it (FUG-413, FUG-414): the host's Enter action and
//! blocked reason, the session's facts (state, activity, model, vendor, workspace, mode), the permission modes and the
//! prompt queue the host holds. Nothing here derives a rule: the values are drawn as they come.

use super::composer::{EffortChip, Level, Mode, ModeChip};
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
    /// The host's line about the subagents still running while no turn runs; empty otherwise (FUG-592).
    pub background_agents_label: String,
    /// The root the session runs in, by name, never a path.
    pub root_name: String,
    /// The session's effort level; empty for the vendor's default.
    pub effort: String,
    /// The host's reading of the stored resume id: the Resume button shows only when it is set.
    pub resumable: bool,
    /// The host offers Close: the session is stopped and not closed yet.
    pub closable: bool,
    /// The vendor can stop and background a task and the session is live (FUG-548).
    pub background_task_control: bool,
    /// Host wording for the Background button; empty while `background_task_control` is false.
    pub task_background_label: String,
    /// Host wording for the Stop button; empty while `background_task_control` is false.
    pub task_stop_label: String,
    /// Host wording of "Send now" on a message that waits; empty while the vendor does not offer it (FUG-684).
    pub send_now_label: String,
    pub send_now_tooltip: String,
    /// The vendor runs a turn it began by itself; `state` stays `ready`.
    pub own_turn: bool,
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
            background_agents_label: s.background_agents_label,
            root_name: s.root_name,
            effort: s.effort,
            resumable: s.resumable,
            closable: s.closable,
            background_task_control: s.background_task_control,
            task_background_label: s.task_background_label,
            task_stop_label: s.task_stop_label,
            own_turn: s.own_turn,
            send_now_label: s.send_now_label,
            send_now_tooltip: s.send_now_tooltip,
        }
    }
}

/// The host's banner of a stopped session: its words, and whether a quiet stop needs none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoppedNotice {
    pub title: String,
    /// Why the session stopped.
    pub reason: String,
    /// What to do about it.
    pub next: String,
    /// False for a quiet stop, which Send resumes without a word.
    pub needs_banner: bool,
    /// The line shown in place of `next` while a resume runs.
    pub resuming_hint: String,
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
    /// The banner of a stopped session; `None` when the session runs.
    pub notice: Option<StoppedNotice>,
    pub modes: Vec<Mode>,
    pub mode_chip: ModeChip,
    /// The effort levels the session offers, Auto first; empty when the vendor or the model has none.
    pub effort_options: Vec<Level>,
    pub effort_chip: EffortChip,
    /// Says a model change put the effort back to Auto; empty otherwise.
    pub effort_reset_note: String,
    pub enter: Enter,
    /// The host's sentence for a blocked Enter; empty otherwise.
    pub blocked_reason: String,
    pub session: SessionInfo,
    /// The prompts the host holds, oldest first, and the most it holds.
    pub queue: Vec<QueuedPrompt>,
    pub queue_max: u32,
    /// The host's line about prompts it dropped without sending; empty when there is none.
    pub queue_notice: String,
    /// The commands that start several model runs in one session (the "Quota heavy" warning); empty for a vendor
    /// without any.
    pub multi_agent_commands: Vec<String>,
    /// The context panel's Compact: `None` when the host offers none, else its sentence for why it cannot be pressed
    /// now, empty when it can.
    pub compaction: Option<String>,
    /// The host takes files and folders by their path (`PathRef`).
    pub takes_file_references: bool,
}

impl From<pb::GetComposerStateResponse> for SessionComposer {
    fn from(r: pb::GetComposerStateResponse) -> Self {
        let enter = r.enter_action().into();
        Self {
            stopped: r.stopped,
            send_resumes: r.send_resumes,
            locked_text: r.banner.as_ref().map(|b| b.locked_text.clone()).unwrap_or_default(),
            notice: r.banner.map(|b| StoppedNotice {
                title: b.title,
                reason: b.reason,
                next: b.next,
                needs_banner: b.needs_banner,
                resuming_hint: b.resuming_hint,
            }),
            modes: r.permission_options.into_iter().map(Into::into).collect(),
            mode_chip: r.permission_chip.into(),
            effort_options: r.effort_options.into_iter().map(|e| Level { id: e.id, label: e.label }).collect(),
            effort_chip: r.effort_chip.into(),
            effort_reset_note: r.effort_reset_note,
            enter,
            blocked_reason: r.blocked_reason,
            session: r.session.map(Into::into).unwrap_or_default(),
            queue: r.queue.into_iter().map(|q| QueuedPrompt { id: q.id, preview: q.preview }).collect(),
            queue_max: u32::try_from(r.queue_max).unwrap_or_default(),
            queue_notice: r.queue_notice,
            multi_agent_commands: r.multi_agent_commands.into_iter().filter(|c| c.len() <= 64).take(16).collect(),
            compaction: r.compaction.map(|c| c.disabled_reason),
            takes_file_references: r.takes_file_references,
        }
    }
}

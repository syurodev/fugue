//! What a composer command shows in a log: never the prompt.

use super::ComposerCommand;

/// The name and ids of a command and the size of its text: never the prompt itself.
impl std::fmt::Debug for ComposerCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ReadSession { session_id } => f.debug_struct("ReadSession").field("session_id", session_id).finish(),
            Self::ReadDraft { workspace_id, .. } => f.debug_struct("ReadDraft").field("workspace_id", workspace_id).finish_non_exhaustive(),
            // The query and path are words of the prompt: not shown.
            Self::Menu { ticket, session_id, .. } => {
                f.debug_struct("Menu").field("ticket", ticket).field("session_id", session_id).finish_non_exhaustive()
            }
            // The names of files are the user's own data: only how many there are.
            Self::CheckFiles { ticket, session_id, files, .. } => {
                f.debug_struct("CheckFiles").field("ticket", ticket).field("session_id", session_id).field("files", &files.len()).finish()
            }
            Self::Start { command_id, spec, text, .. } => f
                .debug_struct("Start")
                .field("command_id", command_id)
                .field("workspace_id", &spec.workspace_id)
                .field("text_bytes", &text.len())
                .finish_non_exhaustive(),
            Self::Send { command_id, session_id, text, .. }
            | Self::Steer { command_id, session_id, text, .. }
            | Self::QueuePrompt { command_id, session_id, text, .. } => f
                .debug_struct(match self {
                    Self::Send { .. } => "Send",
                    Self::Steer { .. } => "Steer",
                    _ => "QueuePrompt",
                })
                .field("command_id", command_id)
                .field("session_id", session_id)
                .field("text_bytes", &text.len())
                .finish_non_exhaustive(),
            Self::Compact { command_id, session_id } => {
                f.debug_struct("Compact").field("command_id", command_id).field("session_id", session_id).finish()
            }
            Self::CancelPrompts { command_id, session_id, prompt_id } => f
                .debug_struct("CancelPrompts")
                .field("command_id", command_id)
                .field("session_id", session_id)
                .field("prompt_id", prompt_id)
                .finish(),
            Self::Interrupt { command_id, session_id } => {
                f.debug_struct("Interrupt").field("command_id", command_id).field("session_id", session_id).finish()
            }
            Self::BackgroundTask { command_id, session_id, tool_use_id } => f
                .debug_struct("BackgroundTask")
                .field("command_id", command_id)
                .field("session_id", session_id)
                .field("tool_use_id", tool_use_id)
                .finish(),
            Self::StopTask { command_id, session_id, task_id } => f
                .debug_struct("StopTask")
                .field("command_id", command_id)
                .field("session_id", session_id)
                .field("task_id", task_id)
                .finish(),
            Self::SendNow { command_id, session_id, item_id } => {
                f.debug_struct("SendNow").field("command_id", command_id).field("session_id", session_id).field("item_id", item_id).finish()
            }
            Self::CancelQueued { command_id, session_id } => {
                f.debug_struct("CancelQueued").field("command_id", command_id).field("session_id", session_id).finish()
            }
            Self::Resume { command_id, session_id } | Self::Close { command_id, session_id } => f
                .debug_struct(if matches!(self, Self::Resume { .. }) { "Resume" } else { "Close" })
                .field("command_id", command_id)
                .field("session_id", session_id)
                .finish(),
            Self::SetMode { command_id, session_id, mode } => {
                f.debug_struct("SetMode").field("command_id", command_id).field("session_id", session_id).field("mode", mode).finish()
            }
            Self::SetModel { command_id, session_id, model } => {
                f.debug_struct("SetModel").field("command_id", command_id).field("session_id", session_id).field("model", model).finish()
            }
            Self::SetEffort { command_id, session_id, effort } => {
                f.debug_struct("SetEffort").field("command_id", command_id).field("session_id", session_id).field("effort", effort).finish()
            }
        }
    }
}

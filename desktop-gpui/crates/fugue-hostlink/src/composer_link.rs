//! The composer side of the link thread (FUG-413): the commands the store sends and the answers. Same shape as
//! `session_tree_link.rs` and `vault_link.rs`. The composer has no topic of its own: it is read again when the
//! `vendor-sessions` signal that already feeds the tree arrives (the store forwards it).
//!
//! A prompt travels inside a command and is never kept here or logged: no type in this file has a `Debug` that
//! shows it.

use std::sync::atomic::{AtomicU64, Ordering};

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::composer::{Choice, Draft, StartSpec};
use super::composer_session::SessionComposer;
use super::error::LinkError;
use super::worker::Updates;
use super::Update;

/// What the store asks of the link. Reads answer with `ComposerUpdate::{State, Draft}`, writes with the rest.
pub enum ComposerCommand {
    /// What a session's composer may do and the session's facts: one call, `GetComposerState`.
    ReadSession {
        session_id: String,
    },
    /// The draft composer of a workspace; `choice` is `None` for the host's defaults. `session_id` names the open
    /// session whose model menu this read is for (several sessions may ask about one workspace); `None` for a new
    /// session's draft.
    ReadDraft {
        workspace_id: String,
        choice: Option<Choice>,
        session_id: Option<String>,
        /// The composer that asked (`ComposerCommand::stamped`), echoed in the answer so it reaches that composer alone.
        requester: u64,
    },
    /// Starts a session, then sends the first prompt to it.
    Start {
        command_id: String,
        spec: StartSpec,
        text: String,
        /// The composer that asked, echoed in the answer.
        requester: u64,
    },
    Send {
        command_id: String,
        session_id: String,
        text: String,
    },
    Steer {
        command_id: String,
        session_id: String,
        text: String,
    },
    /// Holds the prompt on the host until the turn ends.
    QueuePrompt {
        command_id: String,
        session_id: String,
        text: String,
    },
    /// Drops one held prompt, or every one when `prompt_id` is empty.
    CancelPrompts {
        command_id: String,
        session_id: String,
        prompt_id: String,
    },
    Interrupt {
        command_id: String,
        session_id: String,
    },
    BackgroundTask {
        command_id: String,
        session_id: String,
        tool_use_id: String,
    },
    StopTask {
        command_id: String,
        session_id: String,
        task_id: String,
    },
    CancelQueued {
        command_id: String,
        session_id: String,
    },
    /// Resumes a stopped session (the banner's Resume).
    Resume {
        command_id: String,
        session_id: String,
    },
    /// Closes a stopped session (the banner's Close).
    Close {
        command_id: String,
        session_id: String,
    },
    SetMode {
        command_id: String,
        session_id: String,
        mode: String,
    },
    SetModel {
        command_id: String,
        session_id: String,
        model: String,
    },
}

/// The name and ids of a command and the size of its text: never the prompt itself.
impl std::fmt::Debug for ComposerCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ReadSession { session_id } => f.debug_struct("ReadSession").field("session_id", session_id).finish(),
            Self::ReadDraft { workspace_id, .. } => f.debug_struct("ReadDraft").field("workspace_id", workspace_id).finish_non_exhaustive(),
            Self::Start { command_id, spec, text, .. } => f
                .debug_struct("Start")
                .field("command_id", command_id)
                .field("workspace_id", &spec.workspace_id)
                .field("text_bytes", &text.len())
                .finish_non_exhaustive(),
            Self::Send { command_id, session_id, text }
            | Self::Steer { command_id, session_id, text }
            | Self::QueuePrompt { command_id, session_id, text } => f
                .debug_struct(match self {
                    Self::Send { .. } => "Send",
                    Self::Steer { .. } => "Steer",
                    _ => "QueuePrompt",
                })
                .field("command_id", command_id)
                .field("session_id", session_id)
                .field("text_bytes", &text.len())
                .finish_non_exhaustive(),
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
        }
    }
}

impl ComposerCommand {
    /// The command with `token` as the composer that asked: only a draft read and a start carry it, and the answer echoes it.
    pub fn stamped(mut self, token: u64) -> Self {
        if let Self::ReadDraft { requester, .. } | Self::Start { requester, .. } = &mut self {
            *requester = token;
        }
        self
    }
}

/// Which write an answer is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Write {
    Send,
    Steer,
    QueuePrompt,
    CancelPrompts,
    Interrupt,
    BackgroundTask,
    StopTask,
    CancelQueued,
    Resume,
    Close,
    SetMode,
    SetModel,
}

/// A started session. The first prompt may still have failed: the session exists and the text stays typed.
#[derive(Clone, Debug)]
pub struct Started {
    pub session_id: String,
    /// The id the start went under: the first send's id comes from it, so a retry of that send attaches to the original.
    pub command_id: String,
    pub sent: Result<(), RpcFailure>,
}

/// The command id of a start's first send.
pub fn start_send_id(start_id: &str) -> String {
    format!("{start_id}.send")
}

/// What the composer link tells the UI. `seq` is the number the read took when it started: a later read has a
/// higher one, so the store drops an answer that arrives after a newer one.
#[derive(Clone, Debug)]
pub enum ComposerUpdate {
    State {
        seq: u64,
        session_id: String,
        result: Result<Box<SessionComposer>, RpcFailure>,
    },
    /// `session_id` is the one the read was made for (see `ComposerCommand::ReadDraft`).
    Draft {
        seq: u64,
        workspace_id: String,
        session_id: Option<String>,
        result: Result<Box<Draft>, RpcFailure>,
        /// The composer that asked: a new session's draft answer is for that composer only.
        requester: u64,
    },
    Written {
        op: Write,
        session_id: String,
        result: Result<(), RpcFailure>,
    },
    /// The host's sentence for the refusal of a resume or close that follows (`ComposerUpdate::Written`), for the same session.
    Line {
        session_id: String,
        text: String,
    },
    /// The host's own line about a write that dropped nothing (a cancel of a prompt already sent).
    Note {
        session_id: String,
        text: String,
    },
    /// A draft's start; `workspace_id` names the draft it came from.
    Started {
        workspace_id: String,
        result: Result<Started, RpcFailure>,
        /// The composer whose draft started it.
        requester: u64,
    },
}

/// Rises with every read, across the whole process; taken before the call runs.
static CALL_SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    CALL_SEQ.fetch_add(1, Ordering::Relaxed) + 1
}

fn reply(updates: &Updates, update: ComposerUpdate) {
    updates.send(Update::Composer(update));
}

/// The host's own sentence for a refused resume or close, sent just before the write's answer so the store has it when the
/// failure is applied. Nothing is sent when the host gave none (the client then words the code).
pub(crate) fn refusal_line<T>(updates: &Updates, session_id: &str, result: &Result<T, LinkError>) {
    if let Err(LinkError::Refused(host)) = result {
        if let Some(text) = host.user_message() {
            reply(updates, ComposerUpdate::Line { session_id: session_id.to_owned(), text: text.to_owned() });
        }
    }
}

/// Runs a command on its own task and reports its answer.
pub fn dispatch(client: &HostClient, updates: &Updates, command: ComposerCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    let seq = next_seq();
    tokio::spawn(async move {
        let failed = RpcFailure::from;
        match command {
            ComposerCommand::ReadSession { session_id } => {
                let result = client.composer_state(&session_id).await.map(Box::new).map_err(failed);
                reply(&updates, ComposerUpdate::State { seq, session_id, result });
            }
            ComposerCommand::ReadDraft { workspace_id, choice, session_id, requester } => {
                let result = client.draft(&workspace_id, choice).await.map(Box::new).map_err(failed);
                reply(&updates, ComposerUpdate::Draft { seq, workspace_id, session_id, result, requester });
            }
            ComposerCommand::Start { command_id, spec, text, requester } => {
                let workspace_id = spec.workspace_id.clone();
                let result = match client.start_session(&command_id, spec).await {
                    Ok(session_id) => {
                        // The send is its own call under its own id; a retry of the start does not repeat it.
                        let sent = client.send(&start_send_id(&command_id), &session_id, text).await.map_err(failed);
                        Ok(Started { session_id, command_id, sent })
                    }
                    Err(err) => Err(failed(err)),
                };
                reply(&updates, ComposerUpdate::Started { workspace_id, result, requester });
            }
            ComposerCommand::Send { command_id, session_id, text } => {
                let result = client.send(&command_id, &session_id, text).await.map_err(failed);
                reply(&updates, ComposerUpdate::Written { op: Write::Send, session_id, result });
            }
            ComposerCommand::Steer { command_id, session_id, text } => {
                let result = client.steer(&command_id, &session_id, text).await.map_err(failed);
                reply(&updates, ComposerUpdate::Written { op: Write::Steer, session_id, result });
            }
            ComposerCommand::QueuePrompt { command_id, session_id, text } => {
                let result = client.queue_prompt(&command_id, &session_id, text).await.map_err(failed);
                reply(&updates, ComposerUpdate::Written { op: Write::QueuePrompt, session_id, result });
            }
            ComposerCommand::CancelPrompts { command_id, session_id, prompt_id } => {
                let result = client.cancel_queued_prompts(&command_id, &session_id, &prompt_id).await.map_err(failed);
                let note = result.as_ref().ok().filter(|message| !message.is_empty()).cloned();
                reply(
                    &updates,
                    ComposerUpdate::Written { op: Write::CancelPrompts, session_id: session_id.clone(), result: result.map(drop) },
                );
                if let Some(text) = note {
                    reply(&updates, ComposerUpdate::Note { session_id, text });
                }
            }
            ComposerCommand::Interrupt { command_id, session_id } => {
                let result = client.interrupt(&command_id, &session_id).await.map_err(failed);
                reply(&updates, ComposerUpdate::Written { op: Write::Interrupt, session_id, result });
            }
            ComposerCommand::BackgroundTask { command_id, session_id, tool_use_id } => {
                let result = client.background_session_task(&command_id, &session_id, &tool_use_id).await.map(drop).map_err(failed);
                reply(&updates, ComposerUpdate::Written { op: Write::BackgroundTask, session_id, result });
            }
            ComposerCommand::StopTask { command_id, session_id, task_id } => {
                let result = client.stop_session_task(&command_id, &session_id, &task_id).await.map_err(failed);
                reply(&updates, ComposerUpdate::Written { op: Write::StopTask, session_id, result });
            }
            ComposerCommand::CancelQueued { command_id, session_id } => {
                let result = client.cancel_queued(&command_id, &session_id).await.map_err(failed);
                reply(&updates, ComposerUpdate::Written { op: Write::CancelQueued, session_id, result });
            }
            ComposerCommand::Resume { command_id, session_id } => {
                let result = client.resume_session(&command_id, &session_id).await;
                refusal_line(&updates, &session_id, &result);
                reply(&updates, ComposerUpdate::Written { op: Write::Resume, session_id, result: result.map_err(failed) });
            }
            ComposerCommand::Close { command_id, session_id } => {
                let result = client.close_session(&command_id, &session_id).await;
                refusal_line(&updates, &session_id, &result);
                reply(&updates, ComposerUpdate::Written { op: Write::Close, session_id, result: result.map_err(failed) });
            }
            ComposerCommand::SetMode { command_id, session_id, mode } => {
                let result = client.set_mode(&command_id, &session_id, &mode).await.map_err(failed);
                reply(&updates, ComposerUpdate::Written { op: Write::SetMode, session_id, result });
            }
            ComposerCommand::SetModel { command_id, session_id, model } => {
                let result = client.set_model(&command_id, &session_id, &model).await.map_err(failed);
                reply(&updates, ComposerUpdate::Written { op: Write::SetModel, session_id, result });
            }
        }
    });
}

/// The answers a command gets when it cannot leave the app: a lost connection, for each answer it would have had.
pub fn refused(command: &ComposerCommand) -> Vec<ComposerUpdate> {
    let failure = || RpcFailure { code: "unavailable".into() };
    let write = |op, session_id: &String| ComposerUpdate::Written { op, session_id: session_id.clone(), result: Err(failure()) };
    match command {
        ComposerCommand::ReadSession { session_id } => {
            vec![ComposerUpdate::State { seq: next_seq(), session_id: session_id.clone(), result: Err(failure()) }]
        }
        ComposerCommand::ReadDraft { workspace_id, session_id, requester, .. } => {
            vec![ComposerUpdate::Draft {
                seq: next_seq(),
                workspace_id: workspace_id.clone(),
                session_id: session_id.clone(),
                result: Err(failure()),
                requester: *requester,
            }]
        }
        ComposerCommand::Start { spec, requester, .. } => {
            vec![ComposerUpdate::Started { workspace_id: spec.workspace_id.clone(), result: Err(failure()), requester: *requester }]
        }
        ComposerCommand::Send { session_id, .. } => vec![write(Write::Send, session_id)],
        ComposerCommand::Steer { session_id, .. } => vec![write(Write::Steer, session_id)],
        ComposerCommand::QueuePrompt { session_id, .. } => vec![write(Write::QueuePrompt, session_id)],
        ComposerCommand::CancelPrompts { session_id, .. } => vec![write(Write::CancelPrompts, session_id)],
        ComposerCommand::Interrupt { session_id, .. } => vec![write(Write::Interrupt, session_id)],
        ComposerCommand::BackgroundTask { session_id, .. } => vec![write(Write::BackgroundTask, session_id)],
        ComposerCommand::StopTask { session_id, .. } => vec![write(Write::StopTask, session_id)],
        ComposerCommand::CancelQueued { session_id, .. } => vec![write(Write::CancelQueued, session_id)],
        ComposerCommand::Resume { session_id, .. } => vec![write(Write::Resume, session_id)],
        ComposerCommand::Close { session_id, .. } => vec![write(Write::Close, session_id)],
        ComposerCommand::SetMode { session_id, .. } => vec![write(Write::SetMode, session_id)],
        ComposerCommand::SetModel { session_id, .. } => vec![write(Write::SetModel, session_id)],
    }
}

/// While there is no connection nothing can run; the store is told so it does not wait for an answer.
pub fn refuse(updates: &Updates, command: ComposerCommand) {
    for update in refused(&command) {
        reply(updates, update);
    }
}

#[cfg(test)]
#[path = "composer_link_tests.rs"]
mod tests;

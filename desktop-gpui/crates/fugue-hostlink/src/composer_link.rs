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
use super::composer_files::{FileCandidate, FileVerdict, Upload};
use super::composer_menu::{MenuAnswer, MenuRead};
use super::composer_session::SessionComposer;
use super::error::LinkError;
use super::session_tree::VendorKind;
use super::worker::Updates;
use super::Update;

/// What the store asks of the link. Reads answer with `ComposerUpdate::{State, Draft, Menu}`, writes with the rest.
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
    /// What a caret menu needs (FUG-579). `ticket` names this request: the view takes only the answer to the last one it
    /// made. `session_id` is the composer's open session, `None` for a draft, which `requester` then names.
    Menu {
        ticket: u64,
        session_id: Option<String>,
        requester: u64,
        read: MenuRead,
    },
    /// The files a composer means to attach, those attached first; names and sizes only. `ticket` names the question,
    /// `session_id` or `requester` the composer, as in `Menu`.
    CheckFiles {
        ticket: u64,
        session_id: Option<String>,
        requester: u64,
        vendor: VendorKind,
        files: Vec<FileCandidate>,
    },
    /// Starts a session, then sends the first prompt to it.
    Start {
        command_id: String,
        /// The id of the first send. It is the composer's, so only a repeat of the very same prompt reuses it.
        send_id: String,
        spec: StartSpec,
        text: String,
        files: Vec<Upload>,
        /// The composer that asked, echoed in the answer.
        requester: u64,
    },
    Send {
        command_id: String,
        session_id: String,
        text: String,
        files: Vec<Upload>,
    },
    Steer {
        command_id: String,
        session_id: String,
        text: String,
        files: Vec<Upload>,
    },
    /// Holds the prompt on the host until the turn ends.
    QueuePrompt {
        command_id: String,
        session_id: String,
        text: String,
        files: Vec<Upload>,
    },
    /// Drops one held prompt, or every one when `prompt_id` is empty.
    CancelPrompts {
        command_id: String,
        session_id: String,
        prompt_id: String,
    },
    /// The context panel's Compact. Answered as `Write::Compact`.
    Compact {
        command_id: String,
        session_id: String,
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
    SetEffort {
        command_id: String,
        session_id: String,
        effort: String,
    },
    /// "Send now" on the waiting message `item_id` (FUG-684). Apart from the writes: a send in flight must not hold it.
    SendNow {
        command_id: String,
        session_id: String,
        item_id: String,
    },
}

#[path = "composer_link_debug.rs"]
mod debug;

#[path = "composer_link_refused.rs"]
mod refusals;
pub use refusals::{refuse, refused};

impl ComposerCommand {
    /// The command with `token` as the composer that asked: only a draft read, a menu, a file check and a start carry it, and the answer echoes it.
    pub fn stamped(mut self, token: u64) -> Self {
        if let Self::ReadDraft { requester, .. }
        | Self::Menu { requester, .. }
        | Self::CheckFiles { requester, .. }
        | Self::Start { requester, .. } = &mut self
        {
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
    Compact,
    Interrupt,
    BackgroundTask,
    StopTask,
    CancelQueued,
    Resume,
    Close,
    SetMode,
    SetModel,
    SetEffort,
}

/// A started session. The first prompt may still have failed: the session exists and the text stays typed.
#[derive(Clone, Debug)]
pub struct Started {
    pub session_id: String,
    /// The id the first send went under: a retry of that send attaches to the original.
    pub send_id: String,
    pub sent: Result<(), RpcFailure>,
}

/// The command id of the first send of a start made under `start_id`.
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
    Menu {
        ticket: u64,
        session_id: Option<String>,
        requester: u64,
        result: Result<Box<MenuAnswer>, RpcFailure>,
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
    /// The answer to `CheckFiles`, one verdict per file in the order asked.
    Checked {
        ticket: u64,
        session_id: Option<String>,
        requester: u64,
        result: Result<Vec<FileVerdict>, RpcFailure>,
    },
    Written {
        op: Write,
        session_id: String,
        result: Result<(), RpcFailure>,
    },
    /// The answer to `SendNow`.
    Hurried {
        session_id: String,
        item_id: String,
        /// The command of the press that is answered.
        command_id: String,
        /// The host's sentence for a refusal.
        line: Option<String>,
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

/// The host's own sentence for a refused write (resume, close, send, steer, queued prompt, or a change of mode, model or effort), sent just before the write's answer so the store has it when the
/// failure is applied. Nothing is sent when the host gave none (the client then words the code).
pub(crate) fn refusal_line<T>(updates: &Updates, session_id: &str, result: &Result<T, LinkError>) {
    if let Some(text) = refusal_text(result) {
        reply(updates, ComposerUpdate::Line { session_id: session_id.to_owned(), text });
    }
}

fn refusal_text<T>(result: &Result<T, LinkError>) -> Option<String> {
    let Err(LinkError::Refused(host)) = result else { return None };
    host.user_message().map(str::to_owned)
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
            ComposerCommand::Menu { ticket, session_id, requester, read } => {
                let result = client.menu_read(read).await.map(Box::new).map_err(failed);
                reply(&updates, ComposerUpdate::Menu { ticket, session_id, requester, result });
            }
            ComposerCommand::CheckFiles { ticket, session_id, requester, vendor, files } => {
                let result = client.check_attachments(vendor, files).await.map_err(failed);
                reply(&updates, ComposerUpdate::Checked { ticket, session_id, requester, result });
            }
            ComposerCommand::Start { command_id, send_id, spec, text, files, requester } => {
                let workspace_id = spec.workspace_id.clone();
                let result = match client.start_session(&command_id, spec).await {
                    Ok(session_id) => {
                        // The send is its own call under its own id; a retry of the start does not repeat it.
                        let sent = client.send(&send_id, &session_id, text, files).await.map_err(failed);
                        Ok(Started { session_id, send_id, sent })
                    }
                    Err(err) => Err(failed(err)),
                };
                reply(&updates, ComposerUpdate::Started { workspace_id, result, requester });
            }
            ComposerCommand::Send { command_id, session_id, text, files } => {
                let result = client.send(&command_id, &session_id, text, files).await;
                refusal_line(&updates, &session_id, &result);
                reply(&updates, ComposerUpdate::Written { op: Write::Send, session_id, result: result.map_err(failed) });
            }
            ComposerCommand::Steer { command_id, session_id, text, files } => {
                let result = client.steer(&command_id, &session_id, text, files).await;
                refusal_line(&updates, &session_id, &result);
                reply(&updates, ComposerUpdate::Written { op: Write::Steer, session_id, result: result.map_err(failed) });
            }
            ComposerCommand::QueuePrompt { command_id, session_id, text, files } => {
                let result = client.queue_prompt(&command_id, &session_id, text, files).await;
                refusal_line(&updates, &session_id, &result);
                reply(&updates, ComposerUpdate::Written { op: Write::QueuePrompt, session_id, result: result.map_err(failed) });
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
            ComposerCommand::Compact { command_id, session_id } => {
                let result = client.compact(&command_id, &session_id).await;
                refusal_line(&updates, &session_id, &result);
                reply(&updates, ComposerUpdate::Written { op: Write::Compact, session_id, result: result.map_err(failed) });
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
                let result = client.set_mode(&command_id, &session_id, &mode).await;
                refusal_line(&updates, &session_id, &result);
                reply(&updates, ComposerUpdate::Written { op: Write::SetMode, session_id, result: result.map_err(failed) });
            }
            ComposerCommand::SetModel { command_id, session_id, model } => {
                let result = client.set_model(&command_id, &session_id, &model).await;
                refusal_line(&updates, &session_id, &result);
                reply(&updates, ComposerUpdate::Written { op: Write::SetModel, session_id, result: result.map_err(failed) });
            }
            ComposerCommand::SetEffort { command_id, session_id, effort } => {
                let result = client.set_effort(&command_id, &session_id, &effort).await;
                refusal_line(&updates, &session_id, &result);
                reply(&updates, ComposerUpdate::Written { op: Write::SetEffort, session_id, result: result.map_err(failed) });
            }
            ComposerCommand::SendNow { command_id, session_id, item_id } => {
                let result = client.send_waiting_now(&command_id, &session_id, &item_id).await;
                let line = refusal_text(&result);
                reply(&updates, ComposerUpdate::Hurried { session_id, item_id, command_id, line, result: result.map_err(failed) });
            }
        }
    });
}

#[cfg(test)]
#[path = "composer_link_refusal_tests.rs"]
mod refusal_tests;

#[cfg(test)]
#[path = "composer_link_tests.rs"]
mod tests;

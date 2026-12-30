//! The answers a composer command gets when it cannot leave the app (FUG-413), and the sentence of a refusal by the host. A continuation of `composer_link.rs`.

use super::{next_seq, reply, ComposerCommand, ComposerUpdate, Started, Write};
use crate::accounts::RpcFailure;
use crate::client::HostClient;
use crate::composer_files::Upload;
use crate::error::LinkError;
use crate::worker::Updates;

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
        ComposerCommand::Menu { ticket, session_id, requester, .. } => {
            vec![ComposerUpdate::Menu { ticket: *ticket, session_id: session_id.clone(), requester: *requester, result: Err(failure()) }]
        }
        ComposerCommand::CheckFiles { ticket, session_id, requester, .. } => {
            vec![ComposerUpdate::Checked { ticket: *ticket, session_id: session_id.clone(), requester: *requester, result: Err(failure()) }]
        }
        ComposerCommand::Start { spec, requester, .. } => {
            vec![ComposerUpdate::Started { workspace_id: spec.workspace_id.clone(), result: Err(failure()), requester: *requester }]
        }
        ComposerCommand::Send { session_id, .. } => vec![write(Write::Send, session_id)],
        ComposerCommand::Steer { session_id, .. } => vec![write(Write::Steer, session_id)],
        ComposerCommand::QueuePrompt { session_id, .. } => vec![write(Write::QueuePrompt, session_id)],
        ComposerCommand::CancelPrompts { session_id, .. } => vec![write(Write::CancelPrompts, session_id)],
        ComposerCommand::Compact { session_id, .. } => vec![write(Write::Compact, session_id)],
        ComposerCommand::Interrupt { session_id, .. } => vec![write(Write::Interrupt, session_id)],
        ComposerCommand::BackgroundTask { session_id, .. } => vec![write(Write::BackgroundTask, session_id)],
        ComposerCommand::StopTask { session_id, .. } => vec![write(Write::StopTask, session_id)],
        ComposerCommand::CancelQueued { session_id, .. } => vec![write(Write::CancelQueued, session_id)],
        ComposerCommand::Resume { session_id, .. } => vec![write(Write::Resume, session_id)],
        ComposerCommand::Close { session_id, .. } => vec![write(Write::Close, session_id)],
        ComposerCommand::SetMode { session_id, .. } => vec![write(Write::SetMode, session_id)],
        ComposerCommand::SetModel { session_id, .. } => vec![write(Write::SetModel, session_id)],
        ComposerCommand::SetEffort { session_id, .. } => vec![write(Write::SetEffort, session_id)],
        ComposerCommand::SendNow { command_id, session_id, item_id } => {
            let (session_id, item_id, command_id) = (session_id.clone(), item_id.clone(), command_id.clone());
            vec![ComposerUpdate::Hurried { session_id, item_id, command_id, line: None, result: Err(failure()) }]
        }
    }
}

/// While there is no connection nothing can run; the store is told so it does not wait for an answer.
pub fn refuse(updates: &Updates, command: ComposerCommand) {
    for update in refused(&command) {
        reply(updates, update);
    }
}

/// The host's own sentence for a refused write (resume, close, send, steer, queued prompt, or a change of mode, model or effort), sent just before the write's answer so the store has it when the
/// failure is applied. Nothing is sent when the host gave none (the client then words the code).
pub(crate) fn refusal_line<T>(updates: &Updates, session_id: &str, result: &Result<T, LinkError>) {
    if let Some(text) = refusal_text(result) {
        reply(updates, ComposerUpdate::Line { session_id: session_id.to_owned(), text });
    }
}

pub(super) fn refusal_text<T>(result: &Result<T, LinkError>) -> Option<String> {
    let Err(LinkError::Refused(host)) = result else { return None };
    host.user_message().map(str::to_owned)
}

/// The first send of a session a draft just started, with the host's sentence if it refused it.
pub(super) async fn first_send(client: &HostClient, session_id: String, send_id: String, text: String, files: Vec<Upload>) -> Started {
    let sent = client.send(&send_id, &session_id, text, files).await;
    let said = refusal_text(&sent);
    Started { session_id, send_id, sent: sent.map_err(RpcFailure::from), said }
}

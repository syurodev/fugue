//! The answers a composer command gets when it cannot leave the app (FUG-413). A continuation of `composer_link.rs`.

use super::{next_seq, reply, ComposerCommand, ComposerUpdate, Write};
use crate::accounts::RpcFailure;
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

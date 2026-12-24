//! The session controls' side of the link thread (FUG-581): the commands the store sends and the answers. Every command
//! names its session and a `ticket`; the answer repeats both, so the store drops one it no longer waits for. The callback
//! address is redacted by its own type.

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::controls::{CallbackUrl, ContextUsage, McpAuth, McpServer};
use super::error::LinkError;
use super::worker::Updates;
use super::Update;

#[derive(Debug)]
pub enum ControlsCommand {
    ReadUsage { ticket: u64, session_id: String },
    ReadMcp { ticket: u64, session_id: String },
    Reconnect { ticket: u64, session_id: String, command_id: String, name: String },
    Toggle { ticket: u64, session_id: String, command_id: String, name: String, enabled: bool },
    Authenticate { ticket: u64, session_id: String, command_id: String, name: String },
    SubmitCallback { ticket: u64, session_id: String, command_id: String, name: String, url: CallbackUrl },
}

/// A refused or failed call: the host's public code and, when it wrote one for the user, its sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlFailure {
    pub code: String,
    pub message: Option<String>,
}

impl From<LinkError> for ControlFailure {
    fn from(err: LinkError) -> Self {
        let message = match &err {
            LinkError::Refused(host) => host.user_message().map(str::to_owned),
            _ => None,
        };
        Self { code: RpcFailure::from(err).code, message }
    }
}

#[derive(Debug)]
pub enum ControlsUpdate {
    Usage {
        ticket: u64,
        session_id: String,
        result: Result<Box<ContextUsage>, ControlFailure>,
    },
    Mcp {
        ticket: u64,
        session_id: String,
        result: Result<Vec<McpServer>, ControlFailure>,
    },
    /// A reconnect, a toggle or a submitted callback.
    Written {
        ticket: u64,
        session_id: String,
        result: Result<(), ControlFailure>,
    },
    Auth {
        ticket: u64,
        session_id: String,
        result: Result<McpAuth, ControlFailure>,
    },
}

impl ControlsUpdate {
    pub fn session_id(&self) -> &str {
        match self {
            Self::Usage { session_id, .. }
            | Self::Mcp { session_id, .. }
            | Self::Written { session_id, .. }
            | Self::Auth { session_id, .. } => session_id,
        }
    }
}

/// Runs a command on its own task and reports its answer.
pub fn dispatch(client: &HostClient, updates: &Updates, command: ControlsCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    tokio::spawn(async move {
        let failed = ControlFailure::from;
        let update = match command {
            ControlsCommand::ReadUsage { ticket, session_id } => {
                let result = client.context_usage(&session_id).await.map(Box::new).map_err(failed);
                ControlsUpdate::Usage { ticket, session_id, result }
            }
            ControlsCommand::ReadMcp { ticket, session_id } => {
                let result = client.mcp_status(&session_id).await.map_err(failed);
                ControlsUpdate::Mcp { ticket, session_id, result }
            }
            ControlsCommand::Reconnect { ticket, session_id, command_id, name } => {
                let result = client.mcp_reconnect(&command_id, &session_id, &name).await.map_err(failed);
                ControlsUpdate::Written { ticket, session_id, result }
            }
            ControlsCommand::Toggle { ticket, session_id, command_id, name, enabled } => {
                let result = client.mcp_toggle(&command_id, &session_id, &name, enabled).await.map_err(failed);
                ControlsUpdate::Written { ticket, session_id, result }
            }
            ControlsCommand::Authenticate { ticket, session_id, command_id, name } => {
                let result = client.mcp_authenticate(&command_id, &session_id, &name).await.map_err(failed);
                ControlsUpdate::Auth { ticket, session_id, result }
            }
            ControlsCommand::SubmitCallback { ticket, session_id, command_id, name, url } => {
                let result = client.mcp_submit_callback(&command_id, &session_id, &name, url).await.map_err(failed);
                ControlsUpdate::Written { ticket, session_id, result }
            }
        };
        updates.send(Update::Controls(update));
    });
}

/// While there is no connection nothing can run; the store is told so it does not wait for an answer.
pub fn refuse(updates: &Updates, command: ControlsCommand) {
    updates.send(Update::Controls(refused(command)));
}

/// The answer a command gets when it cannot leave the app.
pub fn refused(command: ControlsCommand) -> ControlsUpdate {
    let failure = || ControlFailure { code: "unavailable".into(), message: None };
    match command {
        ControlsCommand::ReadUsage { ticket, session_id } => ControlsUpdate::Usage { ticket, session_id, result: Err(failure()) },
        ControlsCommand::ReadMcp { ticket, session_id } => ControlsUpdate::Mcp { ticket, session_id, result: Err(failure()) },
        ControlsCommand::Authenticate { ticket, session_id, .. } => ControlsUpdate::Auth { ticket, session_id, result: Err(failure()) },
        ControlsCommand::Reconnect { ticket, session_id, .. }
        | ControlsCommand::Toggle { ticket, session_id, .. }
        | ControlsCommand::SubmitCallback { ticket, session_id, .. } => {
            ControlsUpdate::Written { ticket, session_id, result: Err(failure()) }
        }
    }
}

//! The switches of a running session (FUG-413, FUG-578): its permission mode, its model and its effort level. The host
//! checks each value; this client only carries the one that was picked.

use super::client::HostClient;
use super::error::LinkError;
use super::methods::{SET_SESSION_EFFORT_RPC, SET_SESSION_MODEL_RPC, SET_SESSION_MODE_RPC};
use super::pb::vendors as pb;

impl HostClient {
    pub async fn set_mode(&self, command_id: &str, session_id: &str, mode: &str) -> Result<(), LinkError> {
        let request =
            pb::SetSessionModeRequest { command_id: command_id.to_owned(), session_id: session_id.to_owned(), mode: mode.to_owned() };
        self.unary(&SET_SESSION_MODE_RPC, &request).await.map(drop)
    }

    pub async fn set_model(&self, command_id: &str, session_id: &str, model: &str) -> Result<(), LinkError> {
        let request =
            pb::SetSessionModelRequest { command_id: command_id.to_owned(), session_id: session_id.to_owned(), model: model.to_owned() };
        self.unary(&SET_SESSION_MODEL_RPC, &request).await.map(drop)
    }

    /// An empty effort is the vendor's default (Auto).
    pub async fn set_effort(&self, command_id: &str, session_id: &str, effort: &str) -> Result<(), LinkError> {
        let request =
            pb::SetSessionEffortRequest { command_id: command_id.to_owned(), session_id: session_id.to_owned(), effort: effort.to_owned() };
        self.unary(&SET_SESSION_EFFORT_RPC, &request).await.map(drop)
    }
}

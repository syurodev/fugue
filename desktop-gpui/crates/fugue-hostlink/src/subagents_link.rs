//! The subagents RPC dispatch on the link thread (FUG-555).

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::error::LinkError;
use super::methods::{TRANSCRIPT_SUBAGENTS_RPC, TRANSCRIPT_SUBAGENT_ROWS_RPC};
use super::subagents::{list_request, rows_request, SubagentList, SubagentRowsPage, SubagentsCommand, SubagentsUpdate};
use super::worker::Updates;
use super::Update;

/// Runs a subagents read on its own task and reports its answer.
pub fn dispatch(client: &HostClient, updates: &Updates, command: SubagentsCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    tokio::spawn(async move {
        let update = match command {
            SubagentsCommand::List { session_id, tag } => {
                let result = client.transcript_subagents(&session_id).await.map(Box::new).map_err(RpcFailure::from);
                SubagentsUpdate::List { session_id, tag, result }
            }
            SubagentsCommand::Rows { session_id, subagent_item_id, before_sequence, tag } => {
                let result = client
                    .transcript_subagent_rows(&session_id, &subagent_item_id, before_sequence)
                    .await
                    .map(Box::new)
                    .map_err(RpcFailure::from);
                SubagentsUpdate::Rows { session_id, subagent_item_id, before_sequence, tag, result }
            }
        };
        updates.send(Update::Subagents(update));
    });
}

/// While there is no connection a read cannot run; report `unavailable` so the store does not wait forever.
pub fn refuse(updates: &Updates, command: SubagentsCommand) {
    let failure = || RpcFailure { code: "unavailable".into() };
    let update = match command {
        SubagentsCommand::List { session_id, tag } => SubagentsUpdate::List { session_id, tag, result: Err(failure()) },
        SubagentsCommand::Rows { session_id, subagent_item_id, before_sequence, tag } => {
            SubagentsUpdate::Rows { session_id, subagent_item_id, before_sequence, tag, result: Err(failure()) }
        }
    };
    updates.send(Update::Subagents(update));
}

impl HostClient {
    /// Lists the subagent runs and summary for one session.
    pub async fn transcript_subagents(&self, session_id: &str) -> Result<SubagentList, LinkError> {
        let response = self.unary(&TRANSCRIPT_SUBAGENTS_RPC, &list_request(session_id)?).await?;
        SubagentList::try_from(response)
    }

    /// Reads one page of rows for a subagent run's transcript.
    pub async fn transcript_subagent_rows(
        &self,
        session_id: &str,
        subagent_item_id: &str,
        before_sequence: u64,
    ) -> Result<SubagentRowsPage, LinkError> {
        let response = self.unary(&TRANSCRIPT_SUBAGENT_ROWS_RPC, &rows_request(session_id, subagent_item_id, before_sequence)?).await?;
        SubagentRowsPage::try_from(response)
    }
}

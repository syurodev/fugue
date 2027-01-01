//! Session-tool group adapter for the agent database read tools (`fugue_db_connections`,
//! `fugue_db_query`, `fugue_db_explain`). Contains no policy, masking, or audit logic of its own:
//! everything delegates to [`DbAgentTools`].

use std::sync::Arc;

use futures::future::BoxFuture;
use futures::FutureExt;
use tokio_util::sync::CancellationToken;

use super::group::{Outcome, Tool, ToolGroup};
use super::tokens::{SessionBinding, SessionTokens};
use crate::services::database::agent::{max_args_bytes, AgentCaller, DbAgentTools};
use crate::services::transcript::Transcripts;

const SESSION_ENDED_ERROR: &str =
    r#"{"status":"error","code":"database.agent_refused","message":"the session ended before the result could be returned"}"#;

pub(crate) struct DbTools {
    tools: Arc<DbAgentTools>,
    transcripts: Arc<Transcripts>,
    tokens: Arc<SessionTokens>,
}

impl DbTools {
    pub(crate) fn new(tools: Arc<DbAgentTools>, transcripts: Arc<Transcripts>, tokens: Arc<SessionTokens>) -> Self {
        Self { tools, transcripts, tokens }
    }
}

impl ToolGroup for DbTools {
    fn tools(&self) -> Vec<Tool> {
        DbAgentTools::descriptors()
            .into_iter()
            .map(|d| Tool { name: d.name, description: d.description.to_owned(), input_schema: d.input_schema })
            .collect()
    }

    fn available(&self, _role: &str) -> bool {
        true
    }

    fn arguments_limit(&self, _tool: &str) -> usize {
        max_args_bytes()
    }

    fn call<'a>(&'a self, caller: &'a SessionBinding, tool: &'static str, arguments: Vec<u8>) -> BoxFuture<'a, Outcome> {
        async move {
            let (workspace_id, team_id) = match self.transcripts.records().snapshot(&caller.session_id).await {
                Ok(rec) => (rec.workspace_id, rec.team_id),
                Err(_) => (String::new(), String::new()),
            };
            let agent_caller = AgentCaller { session_id: caller.session_id.clone(), workspace_id, team_id };
            let cancel = CancellationToken::new();
            let watcher = self.tokens.revocation(caller).map(|mut rev| {
                let tok = cancel.clone();
                tokio::spawn(async move {
                    let _ = rev.changed().await;
                    tok.cancel();
                })
            });
            let res = self.tools.call(&agent_caller, tool, &arguments, cancel).await;
            if let Some(handle) = watcher {
                handle.abort();
            }
            if !self.tokens.live(caller) {
                return Outcome { text: SESSION_ENDED_ERROR.to_owned(), is_error: true, later: None, sent: None };
            }
            let text = if res.content.is_empty() { res.structured.to_string() } else { res.content };
            Outcome { text, is_error: res.is_error, later: None, sent: None }
        }
        .boxed()
    }
}

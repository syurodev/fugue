//! Session-tool group adapter for the agent database read tools (`fugue_db_connections`,
//! `fugue_db_query`, `fugue_db_explain`). Contains no policy, masking, or audit logic of its own:
//! everything delegates to [`DbAgentTools`].

use std::sync::{Arc, Weak};

use fugue_platform::errcode::Code;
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
    /// Weak to break the `SessionTokens -> ToolGroups -> DbTools -> SessionTokens` reference cycle.
    tokens: Weak<SessionTokens>,
}

impl DbTools {
    pub(crate) fn new(tools: Arc<DbAgentTools>, transcripts: Arc<Transcripts>, tokens: Weak<SessionTokens>) -> Self {
        Self { tools, transcripts, tokens }
    }

    async fn caller_for(&self, caller: &SessionBinding) -> AgentCaller {
        // TODO(FUG-731): resolve the team id of a lead session opened before its team existed (DBA-10).
        let (workspace_id, team_id) = match self.transcripts.records().snapshot(&caller.session_id).await {
            Ok(rec) => (rec.workspace_id, rec.team_id),
            Err(_) => (String::new(), String::new()),
        };
        AgentCaller { session_id: caller.session_id.clone(), workspace_id, team_id }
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

    fn on_refused<'a>(&'a self, caller: &'a SessionBinding, tool: &'static str, code: Code) -> BoxFuture<'a, ()> {
        async move {
            let agent_caller = self.caller_for(caller).await;
            self.tools.record_refusal(&agent_caller, tool, code);
        }
        .boxed()
    }

    fn call<'a>(
        &'a self,
        caller: &'a SessionBinding,
        tool: &'static str,
        arguments: Vec<u8>,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Outcome> {
        async move {
            let Some(tokens) = self.tokens.upgrade() else {
                let agent_caller = self.caller_for(caller).await;
                self.tools.record_refusal(&agent_caller, tool, Code::DatabaseAgentRefused);
                return Outcome { text: SESSION_ENDED_ERROR.to_owned(), is_error: true, later: None, sent: None };
            };
            let Some(mut rev) = tokens.revocation(caller) else {
                let agent_caller = self.caller_for(caller).await;
                self.tools.record_refusal(&agent_caller, tool, Code::DatabaseAgentRefused);
                return Outcome { text: SESSION_ENDED_ERROR.to_owned(), is_error: true, later: None, sent: None };
            };
            let agent_caller = self.caller_for(caller).await;
            let _drop_cancel = cancel.clone().drop_guard();
            let tok = cancel.clone();
            let watcher = tokio::spawn(async move {
                let _ = rev.changed().await;
                tok.cancel();
            });
            let res = self.tools.call(&agent_caller, tool, &arguments, cancel).await;
            watcher.abort();
            if !tokens.live(caller) {
                return Outcome { text: SESSION_ENDED_ERROR.to_owned(), is_error: true, later: None, sent: None };
            }
            let text = if res.content.is_empty() { res.structured.to_string() } else { res.content };
            Outcome { text, is_error: res.is_error, later: None, sent: None }
        }
        .boxed()
    }
}

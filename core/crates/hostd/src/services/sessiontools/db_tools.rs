//! Session-tool group adapter for the agent database read tools (`fugue_db_connections`,
//! `fugue_db_schema`, `fugue_db_query`, `fugue_db_explain`, `fugue_db_test`, `fugue_db_history`).
//! Contains no policy, masking, or audit logic of its own: everything delegates to [`DbAgentTools`].

use std::sync::{Arc, Weak};

use fugue_platform::clock::SystemClock;
use fugue_platform::errcode::Code;
use fugue_platform::ids::{IdGenerator, OsRandom, UuidV7};
use fugue_vault::{State as VaultState, Vault};
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio_util::sync::CancellationToken;

use super::group::{Later, Outcome, Tool, ToolGroup};
use super::tokens::{SessionBinding, SessionTokens};
use crate::services::database::agent::{max_args_bytes, AgentCaller, DbAgentTools, TicketState, DB_HISTORY_TOOL, HISTORY_CARD_LIFETIME};
use crate::services::interaction::{Answer, Approvals};
use crate::services::transcript::Transcripts;

const SESSION_ENDED_ERROR: &str =
    r#"{"status":"error","code":"database.agent_refused","message":"the session ended before the result could be returned"}"#;
const HISTORY_CLOSED_ERROR: &str = r#"{"status":"error","code":"database.agent_refused","message":"the user denied the last full history reads: no more are asked about until they send a message"}"#;

fn audit_abandoned_ticket(tools: &DbAgentTools, session_id: String, code: Code) {
    let caller = AgentCaller { session_id, workspace_id: String::new(), team_id: String::new() };
    tools.audit_refusal_only(&caller, DB_HISTORY_TOOL, code);
}

struct PendingTicketGuard {
    tools: Arc<DbAgentTools>,
    ticket_id: String,
    done: bool,
}

impl Drop for PendingTicketGuard {
    fn drop(&mut self) {
        if !self.done {
            if let Some(ticket) = self.tools.tickets().cancel_pending(&self.ticket_id) {
                audit_abandoned_ticket(&self.tools, ticket.session_id, Code::DatabaseAgentRefused);
            }
        }
    }
}

struct ResumeTicketGuard {
    tools: Arc<DbAgentTools>,
    ticket_id: String,
    active: bool,
}

impl Drop for ResumeTicketGuard {
    fn drop(&mut self) {
        if self.active {
            if let Some(ticket) = self.tools.tickets().drop_ticket(&self.ticket_id) {
                audit_abandoned_ticket(&self.tools, ticket.session_id, Code::DatabaseAgentRefused);
            }
        }
    }
}

#[cfg(test)]
type AfterPrepareCardHook = Box<dyn FnOnce(&super::run::RunLimits) + Send>;

pub(crate) struct DbTools {
    tools: Arc<DbAgentTools>,
    transcripts: Arc<Transcripts>,
    approvals: Arc<Approvals>,
    vault: Vault,
    ids: UuidV7,
    /// Weak to break the `SessionTokens -> ToolGroups -> DbTools -> SessionTokens` reference cycle.
    tokens: Weak<SessionTokens>,
    #[cfg(test)]
    after_prepare_card: std::sync::Mutex<Option<AfterPrepareCardHook>>,
}

impl DbTools {
    pub(crate) fn new(
        tools: Arc<DbAgentTools>,
        transcripts: Arc<Transcripts>,
        approvals: Arc<Approvals>,
        vault: Vault,
        tokens: Weak<SessionTokens>,
    ) -> Self {
        Self {
            tools,
            transcripts,
            approvals,
            vault,
            ids: UuidV7::new(Arc::new(SystemClock), Arc::new(OsRandom)),
            tokens,
            #[cfg(test)]
            after_prepare_card: std::sync::Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub(crate) fn set_after_prepare_card_hook(&self, hook: AfterPrepareCardHook) {
        *self.after_prepare_card.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(hook);
    }

    async fn caller_for(&self, caller: &SessionBinding) -> AgentCaller {
        // TODO(FUG-731): resolve the team id of a lead session opened before its team existed (DBA-10).
        let (workspace_id, team_id) = match self.transcripts.records().snapshot(&caller.session_id).await {
            Ok(rec) => (rec.workspace_id, rec.team_id),
            Err(_) => (String::new(), String::new()),
        };
        AgentCaller { session_id: caller.session_id.clone(), workspace_id, team_id }
    }

    async fn start_history_card(
        &self,
        tokens: &Arc<SessionTokens>,
        caller: &SessionBinding,
        agent_caller: &AgentCaller,
        mut rev: tokio::sync::watch::Receiver<()>,
        arguments: &[u8],
        cancel: CancellationToken,
    ) -> Outcome {
        let Some(limits) = tokens.limits(caller) else {
            self.tools.record_refusal(agent_caller, DB_HISTORY_TOOL, Code::DatabaseAgentRefused);
            return Outcome { text: SESSION_ENDED_ERROR.to_owned(), is_error: true, later: None, sent: None };
        };
        if limits.history_closed() {
            self.tools.record_refusal(agent_caller, DB_HISTORY_TOOL, Code::DatabaseAgentRefused);
            return Outcome { text: HISTORY_CLOSED_ERROR.to_owned(), is_error: true, later: None, sent: None };
        }
        let inv_id = match self.ids.new_id() {
            Ok(id) => id,
            Err(_) => {
                self.tools.record_refusal(agent_caller, DB_HISTORY_TOOL, Code::Internal);
                return Outcome {
                    text: r#"{"status":"error","code":"internal","message":"allocate history approval id"}"#.to_owned(),
                    is_error: true,
                    later: None,
                    sent: None,
                };
            }
        };
        let run_key = caller.scoped("history");
        let (ticket_id, spec) = match self.tools.prepare_history_card(agent_caller, &run_key, inv_id, arguments).await {
            Ok(pair) => pair,
            Err(res) => {
                let text = if res.content.is_empty() { res.structured.to_string() } else { res.content };
                return Outcome { text, is_error: res.is_error, later: None, sent: None };
            }
        };
        // Create the drop guard immediately with the ticket so dropping before `ready` is polled
        // still releases the run's pending-card slot.
        let mut guard = PendingTicketGuard { tools: Arc::clone(&self.tools), ticket_id: ticket_id.clone(), done: false };
        #[cfg(test)]
        if let Some(hook) = self.after_prepare_card.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            hook(&limits);
        }
        // Recheck after creating the ticket in case three denials completed concurrently.
        if limits.history_closed() {
            guard.done = true;
            let _ = self.tools.tickets().cancel_pending(&ticket_id);
            self.tools.audit_refusal_only(agent_caller, DB_HISTORY_TOOL, Code::DatabaseAgentRefused);
            return Outcome { text: HISTORY_CLOSED_ERROR.to_owned(), is_error: true, later: None, sent: None };
        }
        let approvals = Arc::clone(&self.approvals);
        let tools = Arc::clone(&self.tools);
        let mut vault_sub = self.vault.observe();
        let tid_wait = ticket_id.clone();
        let wait_lock = async move {
            while vault_sub.changed().await {
                if vault_sub.latest().state != VaultState::Unlocked {
                    break;
                }
            }
        };
        let ready = async move {
            let mut guard = guard;
            let state = tokio::select! {
                biased;
                ans = approvals.confirm(spec, HISTORY_CARD_LIFETIME) => match ans {
                    Ok(Answer::Allowed) => {
                        limits.history_allowed();
                        TicketState::Approved
                    }
                    Ok(Answer::Denied(_)) => {
                        limits.history_denied();
                        TicketState::Denied
                    }
                    Ok(Answer::Withdrawn) => TicketState::Withdrawn,
                    Ok(Answer::Expired) => TicketState::Expired,
                    Err(err)
                        if err.code() == Code::FailedPrecondition
                            && err.message().contains("already has a pending native interaction request") =>
                    {
                        TicketState::Blocked
                    }
                    Ok(Answer::Unusable) | Err(_) => TicketState::Unusable,
                },
                _ = rev.changed() => TicketState::Withdrawn,
                () = wait_lock => TicketState::Withdrawn,
                () = cancel.cancelled() => TicketState::Withdrawn,
            };
            guard.done = true;
            tools.tickets().resolve(&tid_wait, state);
        }
        .boxed();
        Outcome { text: String::new(), is_error: false, later: Some(Later { ready, arguments: ticket_id.into_bytes() }), sent: None }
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

    fn on_later_dropped(&self, _caller: &SessionBinding, tool: &'static str, arguments: &[u8]) {
        if tool == DB_HISTORY_TOOL {
            let ticket_id = String::from_utf8_lossy(arguments);
            if let Some(ticket) = self.tools.tickets().drop_ticket(&ticket_id) {
                audit_abandoned_ticket(&self.tools, ticket.session_id, Code::DatabaseAgentRefused);
            }
        }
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
            if tool == DB_HISTORY_TOOL && DbAgentTools::is_history_scope_all(&arguments) {
                return self.start_history_card(&tokens, caller, &agent_caller, rev, &arguments, cancel).await;
            }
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

    fn resume<'a>(
        &'a self,
        caller: &'a SessionBinding,
        tool: &'static str,
        arguments: Vec<u8>,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Outcome> {
        async move {
            let ticket_id = String::from_utf8_lossy(&arguments).into_owned();
            if tool != DB_HISTORY_TOOL {
                let _ = self.tools.tickets().drop_ticket(&ticket_id);
                return self.call(caller, tool, arguments, cancel).await;
            }
            let mut ticket_guard = ResumeTicketGuard { tools: Arc::clone(&self.tools), ticket_id: ticket_id.clone(), active: true };
            let Some(tokens) = self.tokens.upgrade() else {
                drop(ticket_guard);
                return Outcome { text: SESSION_ENDED_ERROR.to_owned(), is_error: true, later: None, sent: None };
            };
            let Some(mut rev) = tokens.revocation(caller) else {
                drop(ticket_guard);
                return Outcome { text: SESSION_ENDED_ERROR.to_owned(), is_error: true, later: None, sent: None };
            };
            let agent_caller = self.caller_for(caller).await;
            let _drop_cancel = cancel.clone().drop_guard();
            let tok = cancel.clone();
            let watcher = tokio::spawn(async move {
                let _ = rev.changed().await;
                tok.cancel();
            });
            ticket_guard.active = false;
            drop(ticket_guard);
            let res = self.tools.execute_history_with_ticket(&agent_caller, &ticket_id, cancel).await;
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

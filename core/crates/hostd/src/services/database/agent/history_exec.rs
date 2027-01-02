//! Phase 1 (card preparation) and phase 2 (single-use ticket consumption and read) for
//! `fugue_db_history`. Kept separate from `mod.rs` so each file stays under 400 lines.

use std::sync::Arc;
use std::time::Duration;

use fugue_database::{AgentHistoryReq, Connection};
use fugue_interaction::Spec;
use fugue_platform::errcode::Code;
use tokio_util::sync::CancellationToken;

use super::history::{
    build_history_card, conn_snapshot_eq, connection_unchanged, format_history, HistoryArgs, TicketState, DB_HISTORY_TOOL,
    MSG_HISTORY_BLOCKED, MSG_HISTORY_CONN_CHANGED, MSG_HISTORY_DENIED, MSG_HISTORY_EXPIRED, MSG_HISTORY_UNUSABLE, MSG_HISTORY_WITHDRAWN,
};
use super::{err_result, refusal_of, refusal_result, AgentCaller, AgentToolResult, DbAgentTools, PreparedCall};

impl DbAgentTools {
    pub(super) async fn run_history_own(
        &self,
        caller: &AgentCaller,
        conn: &Connection,
        args: &HistoryArgs,
        text_mask: &fugue_database::AgentTextMask,
        cancel: CancellationToken,
    ) -> AgentToolResult {
        let admitted = match self.require_caller_and_vault(caller) {
            Ok(snap) => snap,
            Err(refusal) => return err_result(refusal.code, &refusal.message, None),
        };
        let role_note = match self.db.agent_role_check(&conn.id, &caller.workspace_id, self.limits, cancel.clone()).await {
            Ok(note) => note,
            Err(e) => return refusal_result(refusal_of(e)),
        };
        let req = AgentHistoryReq {
            connection_id: &conn.id,
            workspace_id: &caller.workspace_id,
            caller_session_id: &caller.session_id,
            scope_all: false,
            has_sensitive_patterns: !conn.settings.sensitive_columns.is_empty(),
            search: &args.search,
            limit: args.limit,
            mask: Some(Arc::clone(text_mask)),
            cancel,
        };
        let entries = match self.db.list_history_agent(req).await {
            Ok(list) => list,
            Err(e) => return refusal_result(refusal_of(e)),
        };
        #[cfg(test)]
        self.run_after_history_read_hook().await;
        if self.vault.snapshot() != admitted {
            return err_result(Code::FailedPrecondition, "the vault locked before the result could be returned", None);
        }
        let after = match self.db.agent_resolve_connection(&caller.workspace_id, &conn.id).await {
            Ok(c) => c,
            Err(e) => return refusal_result(refusal_of(e)),
        };
        if !conn_snapshot_eq(conn, &after) {
            return err_result(Code::FailedPrecondition, MSG_HISTORY_CONN_CHANGED, None);
        }
        if self.vault.snapshot() != admitted {
            return err_result(Code::FailedPrecondition, "the vault locked before the result could be returned", None);
        }
        let (content, structured) = format_history(entries, role_note, self.limits.bytes);
        AgentToolResult { content, structured, is_error: false, result_code: "ok" }
    }

    /// Phase 1 of `fugue_db_history` with `scope: "all"`: charges the rate limit, prepares without
    /// side effects, creates a pending host-held ticket (max one per run), and builds the card.
    /// Audits immediately if refused before a card is created.
    pub(crate) async fn prepare_history_card(
        &self,
        caller: &AgentCaller,
        run_key: &str,
        invocation_id: String,
        raw_args: &[u8],
    ) -> Result<(String, Spec), AgentToolResult> {
        let started = self.clock.now();
        let audit_err = |res: AgentToolResult| {
            let ms = u64::try_from(self.clock.now().duration_since(started).unwrap_or(Duration::ZERO).as_millis()).unwrap_or(u64::MAX);
            self.audit.record(&caller.session_id, DB_HISTORY_TOOL, res.result_code, ms);
            res
        };
        if let Err(retry) = self.limiter.allow(caller.limit_key()) {
            return Err(audit_err(err_result(
                Code::DatabaseAgentRateLimited,
                "more than 30 database calls in a minute; wait before the next one",
                Some(retry),
            )));
        }
        let (conn, args) = match self.prepare(caller, DB_HISTORY_TOOL, raw_args).await {
            Ok(PreparedCall::HistoryAll { conn, args }) => (conn, args),
            Ok(_) => {
                return Err(audit_err(err_result(Code::InvalidArgument, "expected scope \"all\"", None)));
            }
            Err(refusal) => return Err(audit_err(refusal_result(refusal))),
        };
        let text_mask = match self.text_mask().await {
            Ok(m) => m,
            Err(res) => return Err(audit_err(res)),
        };
        let spec = match build_history_card(invocation_id, &caller.session_id, &caller.workspace_id, &conn, &args, text_mask.as_ref()) {
            Ok(s) => s,
            Err(refusal) => return Err(audit_err(refusal_result(refusal))),
        };
        let ticket_id = match self.tickets.create_pending(run_key, &caller.session_id, args, &conn) {
            Ok(id) => id,
            Err(refusal) => return Err(audit_err(refusal_result(refusal))),
        };
        Ok((ticket_id, spec))
    }

    /// Phase 2 of `fugue_db_history` with `scope: "all"`: consumes a single-use host-held ticket,
    /// rechecks vault/mask/connection state, runs the role check, reads history only when approved,
    /// and writes the single audit line for the call.
    pub(crate) async fn execute_history_with_ticket(
        &self,
        caller: &AgentCaller,
        ticket_id: &str,
        cancel: CancellationToken,
    ) -> AgentToolResult {
        let started = self.clock.now();
        let res = self.execute_history_ticket_inner(caller, ticket_id, cancel).await;
        let duration_ms = u64::try_from(self.clock.now().duration_since(started).unwrap_or(Duration::ZERO).as_millis()).unwrap_or(u64::MAX);
        self.audit.record(&caller.session_id, DB_HISTORY_TOOL, res.result_code, duration_ms);
        res
    }

    async fn execute_history_ticket_inner(&self, caller: &AgentCaller, ticket_id: &str, cancel: CancellationToken) -> AgentToolResult {
        let Some(ticket) = self.tickets.consume(ticket_id, &caller.session_id) else {
            return err_result(Code::PermissionDenied, MSG_HISTORY_UNUSABLE, None);
        };
        match ticket.state {
            TicketState::Denied => return err_result(Code::PermissionDenied, MSG_HISTORY_DENIED, None),
            TicketState::Withdrawn => return err_result(Code::FailedPrecondition, MSG_HISTORY_WITHDRAWN, None),
            TicketState::Expired => return err_result(Code::DeadlineExceeded, MSG_HISTORY_EXPIRED, None),
            TicketState::Blocked => return err_result(Code::FailedPrecondition, MSG_HISTORY_BLOCKED, None),
            TicketState::Unusable | TicketState::Pending => return err_result(Code::PermissionDenied, MSG_HISTORY_UNUSABLE, None),
            TicketState::Approved => {}
        }
        let admitted = match self.require_caller_and_vault(caller) {
            Ok(snap) => snap,
            Err(refusal) => return err_result(refusal.code, &refusal.message, None),
        };
        let text_mask = match self.text_mask().await {
            Ok(m) => m,
            Err(res) => return res,
        };
        let current = match self.db.agent_resolve_connection(&caller.workspace_id, &ticket.conn_id).await {
            Ok(c) => c,
            Err(e) => return refusal_result(refusal_of(e)),
        };
        if !connection_unchanged(&ticket, &current) {
            return err_result(Code::FailedPrecondition, MSG_HISTORY_CONN_CHANGED, None);
        }
        if let Err(refusal) = Self::refuse_mysql(&current) {
            return refusal_result(refusal);
        }
        let role_note = match self.db.agent_role_check(&current.id, &caller.workspace_id, self.limits, cancel.clone()).await {
            Ok(note) => note,
            Err(e) => return refusal_result(refusal_of(e)),
        };
        let req = AgentHistoryReq {
            connection_id: &current.id,
            workspace_id: &caller.workspace_id,
            caller_session_id: &caller.session_id,
            scope_all: true,
            has_sensitive_patterns: !current.settings.sensitive_columns.is_empty(),
            search: &ticket.args.search,
            limit: ticket.args.limit,
            mask: Some(text_mask),
            cancel,
        };
        let entries = match self.db.list_history_agent(req).await {
            Ok(list) => list,
            Err(e) => return refusal_result(refusal_of(e)),
        };
        #[cfg(test)]
        self.run_after_history_read_hook().await;
        if self.vault.snapshot() != admitted {
            return err_result(Code::FailedPrecondition, "the vault locked before the result could be returned", None);
        }
        let after = match self.db.agent_resolve_connection(&caller.workspace_id, &ticket.conn_id).await {
            Ok(c) => c,
            Err(e) => return refusal_result(refusal_of(e)),
        };
        if !connection_unchanged(&ticket, &after) {
            return err_result(Code::FailedPrecondition, MSG_HISTORY_CONN_CHANGED, None);
        }
        if self.vault.snapshot() != admitted {
            return err_result(Code::FailedPrecondition, "the vault locked before the result could be returned", None);
        }
        let (content, structured) = format_history(entries, role_note, self.limits.bytes);
        AgentToolResult { content, structured, is_error: false, result_code: "ok" }
    }
}

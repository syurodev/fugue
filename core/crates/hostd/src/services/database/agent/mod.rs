//! Host-layer database read tools for agents (`fugue_db_connections`, `fugue_db_schema`,
//! `fugue_db_query`, `fugue_db_explain`, `fugue_db_test`, `fugue_db_history`). Contains zero MCP
//! types and zero vendor names (DBA-01..05).
//!
//! Preparation (`prepare`) has no side effects beyond read-only lookups; execution (`execute`)
//! checks mask readiness and vault snapshots before and after running; `call` enforces the
//! team/session rate limit first and writes one audit log line per call (never SQL or values).

mod agent_format;
mod agent_limit;
mod args;
mod history;
mod history_exec;
mod schema_format;

#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use fugue_database::{AgentCall, AgentLimits, AgentSchemaReq, Connection, Database, Engine};
use fugue_platform::clock::Clock;
use fugue_platform::errcode::{self, Code};
use fugue_vault::{Snapshot, State as VaultState, Vault};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

pub(crate) use agent_format::{
    descriptors, max_args_bytes, ToolDescriptor, DB_CONNECTIONS_TOOL, DB_EXPLAIN_TOOL, DB_QUERY_TOOL, DB_SCHEMA_TOOL, DB_TEST_TOOL,
};
use agent_format::{format_connections, format_error, format_result};
use agent_limit::AgentCallLimiter;
use args::{optional_bool, optional_str, parse_history_args, parse_strict_object, required_str};
pub(crate) use history::{HistoryArgs, HistoryTicketStore, TicketState, DB_HISTORY_TOOL, HISTORY_CARD_LIFETIME};
use schema_format::{format_schema, format_test};

use crate::config::LogLevel;
use crate::log::HostLogger;
use crate::services::transcript::Masker;

const REFUSE_MYSQL: &str = "MySQL is not supported yet for agent database tools";
const REFUSE_HISTORY_NEEDS_CARD: &str = "reading full query history requires user approval";

/// Caller identity built by the host from the session token and stored record (DBA-03).
#[derive(Clone, Debug)]
pub(crate) struct AgentCaller {
    pub(crate) session_id: String,
    pub(crate) workspace_id: String,
    pub(crate) team_id: String,
}

impl AgentCaller {
    // TODO(FUG-731): resolve the team of a lead session opened before the team existed so lead
    // and workers share one 30-call/min budget (DBA-10).
    fn limit_key(&self) -> &str {
        if self.team_id.is_empty() {
            &self.session_id
        } else {
            &self.team_id
        }
    }
}

/// Pure, side-effect-free plan returned by [`DbAgentTools::prepare`] (DBA-02).
pub(crate) enum PreparedCall {
    Connections,
    Schema { conn: Connection, schema: Option<String>, table: Option<String>, filter: String, ddl: bool, refresh: bool },
    Query { conn: Connection, sql: String },
    Explain { conn: Connection, sql: String },
    Test { conn: Connection },
    HistoryOwn { conn: Connection, args: HistoryArgs },
    HistoryAll { conn: Connection, args: HistoryArgs },
}

/// Refusal produced by [`DbAgentTools::prepare`].
#[derive(Clone, Debug)]
pub(crate) struct AgentToolRefusal {
    pub(crate) code: Code,
    pub(crate) message: String,
}

/// Outcome returned by [`DbAgentTools::call`] and [`DbAgentTools::execute`].
#[derive(Clone, Debug)]
pub(crate) struct AgentToolResult {
    pub(crate) content: String,
    pub(crate) structured: Value,
    pub(crate) is_error: bool,
    pub(crate) result_code: &'static str,
}

/// Audit log sink (one line per call; never SQL, values, password, or server text).
pub(crate) trait AuditSink: Send + Sync {
    fn record(&self, session_id: &str, tool: &str, result_code: &str, duration_ms: u64);
}

struct HostAudit(Arc<HostLogger>);

impl AuditSink for HostAudit {
    fn record(&self, session_id: &str, tool: &str, result_code: &str, duration_ms: u64) {
        self.0.log(
            LogLevel::Info,
            &format!("audit=database_agent session_id={session_id} tool={tool} result={result_code} duration_ms={duration_ms}"),
        );
    }
}

#[cfg(test)]
type AfterHistoryReadHook = Box<dyn FnOnce() -> futures::future::BoxFuture<'static, ()> + Send>;

pub(crate) struct DbAgentTools {
    db: Arc<Database>,
    vault: Vault,
    mask: Arc<dyn Masker>,
    clock: Arc<dyn Clock>,
    audit: Arc<dyn AuditSink>,
    limiter: AgentCallLimiter,
    limits: AgentLimits,
    tickets: HistoryTicketStore,
    #[cfg(test)]
    after_history_read: tokio::sync::Mutex<Option<AfterHistoryReadHook>>,
}

impl DbAgentTools {
    pub(crate) fn new(db: Arc<Database>, vault: Vault, mask: Arc<dyn Masker>, clock: Arc<dyn Clock>, logger: Arc<HostLogger>) -> Self {
        Self::with_audit(db, vault, mask, clock, Arc::new(HostAudit(logger)), AgentLimits::default())
    }

    pub(crate) fn with_audit(
        db: Arc<Database>,
        vault: Vault,
        mask: Arc<dyn Masker>,
        clock: Arc<dyn Clock>,
        audit: Arc<dyn AuditSink>,
        limits: AgentLimits,
    ) -> Self {
        let limiter = AgentCallLimiter::new(Arc::clone(&clock));
        Self {
            db,
            vault,
            mask,
            clock,
            audit,
            limiter,
            limits,
            tickets: HistoryTicketStore::default(),
            #[cfg(test)]
            after_history_read: tokio::sync::Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub(crate) async fn set_after_history_read_hook(&self, hook: AfterHistoryReadHook) {
        *self.after_history_read.lock().await = Some(hook);
    }

    #[cfg(test)]
    pub(super) async fn run_after_history_read_hook(&self) {
        let hook = self.after_history_read.lock().await.take();
        if let Some(f) = hook {
            f().await;
        }
    }

    pub(crate) fn descriptors() -> Vec<ToolDescriptor> {
        descriptors()
    }

    pub(crate) fn tickets(&self) -> &HistoryTicketStore {
        &self.tickets
    }

    pub(crate) fn is_history_scope_all(raw_args: &[u8]) -> bool {
        parse_strict_object(raw_args, DB_HISTORY_TOOL).ok().and_then(|m| parse_history_args(&m).ok()).is_some_and(|a| a.scope_all)
    }

    fn require_caller_and_vault(&self, caller: &AgentCaller) -> Result<Snapshot, AgentToolRefusal> {
        if caller.workspace_id.trim().is_empty() {
            return Err(AgentToolRefusal {
                code: Code::DatabaseAgentRefused,
                message: "the session is not bound to a workspace".to_owned(),
            });
        }
        let snap = self.vault.snapshot();
        if snap.state != VaultState::Unlocked {
            return Err(AgentToolRefusal { code: Code::FailedPrecondition, message: "the vault is locked".to_owned() });
        }
        Ok(snap)
    }

    fn refuse_mysql(conn: &Connection) -> Result<(), AgentToolRefusal> {
        if conn.engine != Engine::Postgres {
            return Err(AgentToolRefusal { code: Code::DatabaseAgentRefused, message: REFUSE_MYSQL.to_owned() });
        }
        Ok(())
    }

    /// Pure preparation step: validates caller, vault state, strict JSON arguments, connection
    /// visibility, and SQL classification without running any statement or consuming rate limit.
    pub(crate) async fn prepare(&self, caller: &AgentCaller, tool: &str, raw_args: &[u8]) -> Result<PreparedCall, AgentToolRefusal> {
        self.require_caller_and_vault(caller)?;
        let map = parse_strict_object(raw_args, tool)?;
        match tool {
            DB_CONNECTIONS_TOOL => Ok(PreparedCall::Connections),
            DB_SCHEMA_TOOL => {
                let conn_id = required_str(&map, "connection_id")?;
                let schema = optional_str(&map, "schema")?;
                let table = optional_str(&map, "table")?;
                if table.as_deref().is_some_and(|t| !t.is_empty()) && schema.as_deref().is_none_or(str::is_empty) {
                    return Err(AgentToolRefusal {
                        code: Code::InvalidArgument,
                        message: "schema is required when table is set".to_owned(),
                    });
                }
                let filter = optional_str(&map, "filter")?.unwrap_or_default();
                let ddl = optional_bool(&map, "ddl")?;
                let refresh = optional_bool(&map, "refresh")?;
                let conn = self.db.agent_resolve_connection(&caller.workspace_id, conn_id).await.map_err(refusal_of)?;
                Self::refuse_mysql(&conn)?;
                Ok(PreparedCall::Schema { conn, schema, table, filter, ddl, refresh })
            }
            DB_QUERY_TOOL | DB_EXPLAIN_TOOL => {
                let conn_ref = required_str(&map, "connection")?;
                let sql = required_str(&map, "sql")?;
                let conn = self.db.agent_resolve_connection(&caller.workspace_id, conn_ref).await.map_err(refusal_of)?;
                let check = if tool == DB_EXPLAIN_TOOL { Database::agent_prepare_explain } else { Database::agent_prepare_query };
                check(&conn, sql).map_err(refusal_of)?;
                let sql = sql.to_owned();
                if tool == DB_EXPLAIN_TOOL {
                    Ok(PreparedCall::Explain { conn, sql })
                } else {
                    Ok(PreparedCall::Query { conn, sql })
                }
            }
            DB_TEST_TOOL => {
                let conn_id = required_str(&map, "connection_id")?;
                let conn = self.db.agent_resolve_connection(&caller.workspace_id, conn_id).await.map_err(refusal_of)?;
                Self::refuse_mysql(&conn)?;
                Ok(PreparedCall::Test { conn })
            }
            DB_HISTORY_TOOL => {
                let args = parse_history_args(&map)?;
                let conn = self.db.agent_resolve_connection(&caller.workspace_id, &args.connection_id).await.map_err(refusal_of)?;
                Self::refuse_mysql(&conn)?;
                if args.scope_all {
                    Ok(PreparedCall::HistoryAll { conn, args })
                } else {
                    Ok(PreparedCall::HistoryOwn { conn, args })
                }
            }
            _ => Err(AgentToolRefusal { code: Code::NotFound, message: "the tool is not available".to_owned() }),
        }
    }

    async fn text_mask(&self) -> Result<fugue_database::AgentTextMask, AgentToolResult> {
        if self.mask.ready().await.is_err() {
            return Err(err_result(Code::FailedPrecondition, "the secret mask is not ready", None));
        }
        let mask_fn = Arc::clone(&self.mask);
        Ok(Arc::new(move |s: &str| mask_fn.redact(s).into_owned()))
    }

    /// Executes a prepared call, checking mask readiness and vault epoch before and after.
    pub(crate) async fn execute(&self, caller: &AgentCaller, plan: PreparedCall, cancel: CancellationToken) -> AgentToolResult {
        let admitted = match self.require_caller_and_vault(caller) {
            Ok(snap) => snap,
            Err(refusal) => return err_result(refusal.code, &refusal.message, None),
        };
        let text_mask = match self.text_mask().await {
            Ok(m) => m,
            Err(res) => return res,
        };
        let outcome = match plan {
            PreparedCall::Connections => match self.db.agent_connections(&caller.workspace_id).await {
                Ok(conns) => {
                    let (content, structured) = format_connections(conns, text_mask.as_ref());
                    AgentToolResult { content, structured, is_error: false, result_code: "ok" }
                }
                Err(e) => refusal_result(refusal_of(e)),
            },
            PreparedCall::Schema { conn, schema, table, filter, ddl, refresh } => {
                let req = AgentSchemaReq {
                    conn_id: &conn.id,
                    workspace_id: &caller.workspace_id,
                    schema: schema.as_deref(),
                    table: table.as_deref(),
                    ddl,
                    refresh,
                    limits: self.limits,
                    mask: Some(text_mask),
                    cancel,
                };
                match self.db.agent_schema(req).await {
                    Ok(res) => {
                        let (content, structured) = format_schema(res, &filter, self.limits.bytes);
                        AgentToolResult { content, structured, is_error: false, result_code: "ok" }
                    }
                    Err(e) => refusal_result(refusal_of(e)),
                }
            }
            PreparedCall::Query { conn, sql } => {
                let call = AgentCall {
                    conn: &conn,
                    workspace_id: &caller.workspace_id,
                    session_id: &caller.session_id,
                    sql: &sql,
                    limits: self.limits,
                    mask: Some(text_mask),
                    cancel,
                };
                match self.db.agent_query(call).await {
                    Ok(res) => result_from_agent(res, self.limits.bytes),
                    Err(e) => refusal_result(refusal_of(e)),
                }
            }
            PreparedCall::Explain { conn, sql } => {
                let call = AgentCall {
                    conn: &conn,
                    workspace_id: &caller.workspace_id,
                    session_id: &caller.session_id,
                    sql: &sql,
                    limits: self.limits,
                    mask: Some(text_mask),
                    cancel,
                };
                match self.db.agent_explain(call).await {
                    Ok(res) => result_from_agent(res, self.limits.bytes),
                    Err(e) => refusal_result(refusal_of(e)),
                }
            }
            PreparedCall::Test { conn } => {
                match self.db.agent_test(&conn.id, &caller.workspace_id, self.limits, Some(text_mask), cancel).await {
                    Ok(res) => {
                        let code = if res.ok { "ok" } else { "database.test_failed" };
                        let (content, structured) = format_test(res);
                        AgentToolResult { content, structured, is_error: false, result_code: code }
                    }
                    Err(e) => refusal_result(refusal_of(e)),
                }
            }
            PreparedCall::HistoryOwn { conn, args } => self.run_history_own(caller, &conn, &args, &text_mask, cancel).await,
            PreparedCall::HistoryAll { .. } => err_result(Code::FailedPrecondition, REFUSE_HISTORY_NEEDS_CARD, None),
        };
        if self.vault.snapshot() != admitted {
            return err_result(Code::FailedPrecondition, "the vault locked before the result could be returned", None);
        }
        outcome
    }

    /// Charges the rate limit and records one audit line when a call is refused before reaching
    /// `DbAgentTools::call` (for example oversized arguments or run-queue refusal in `call_group`).
    pub(crate) fn record_refusal(&self, caller: &AgentCaller, tool: &str, code: Code) {
        let _ = self.limiter.allow(caller.limit_key());
        self.audit.record(&caller.session_id, tool, code.as_str(), 0);
    }

    /// Records one audit line for a refusal after the rate limit was already charged.
    pub(crate) fn audit_refusal_only(&self, caller: &AgentCaller, tool: &str, code: Code) {
        self.audit.record(&caller.session_id, tool, code.as_str(), 0);
    }

    /// Full tool entry point: rate limit (including malformed/refused calls), prepare, execute,
    /// and exactly one audit log line.
    pub(crate) async fn call(&self, caller: &AgentCaller, tool: &str, raw_args: &[u8], cancel: CancellationToken) -> AgentToolResult {
        let started = self.clock.now();
        let res = match self.limiter.allow(caller.limit_key()) {
            Err(retry) => {
                err_result(Code::DatabaseAgentRateLimited, "more than 30 database calls in a minute; wait before the next one", Some(retry))
            }
            Ok(()) => match self.prepare(caller, tool, raw_args).await {
                Ok(plan) => self.execute(caller, plan, cancel).await,
                Err(refusal) => err_result(refusal.code, &refusal.message, None),
            },
        };
        let duration_ms = u64::try_from(self.clock.now().duration_since(started).unwrap_or(Duration::ZERO).as_millis()).unwrap_or(u64::MAX);
        self.audit.record(&caller.session_id, tool, res.result_code, duration_ms);
        res
    }
}

fn result_from_agent(res: fugue_database::AgentResult, max_bytes: usize) -> AgentToolResult {
    let code = res.error.as_ref().map_or("ok", |e| e.code.as_str());
    let (content, structured) = format_result(res, max_bytes);
    AgentToolResult { content, structured, is_error: false, result_code: code }
}

fn refusal_of(err: fugue_platform::errcode::Error) -> AgentToolRefusal {
    let (code, message) = errcode::expose(&err);
    AgentToolRefusal { code, message }
}

fn refusal_result(refusal: AgentToolRefusal) -> AgentToolResult {
    err_result(refusal.code, &refusal.message, None)
}

fn err_result(code: Code, message: &str, retry_after: Option<Duration>) -> AgentToolResult {
    let (content, structured) = format_error(code, message, retry_after);
    AgentToolResult { content, structured, is_error: true, result_code: code.as_str() }
}

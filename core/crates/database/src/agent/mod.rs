//! Host-level agent database read API: connection listing/resolution, `agent_query`, and
//! `agent_explain`. Policy, role checks, portal caps, masking, and history sit here so both the
//! session-tool adapter and a future native harness share them identically.

mod exec;
mod plan;
mod plan_io;
mod policy;
mod read;
mod redact;
mod redact_text;
mod role;
mod schema;
mod schema_mask;
mod sources;
mod test_conn;

use std::fmt;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use tokio_util::sync::CancellationToken;

use exec::{exec_agent_pg, AgentExecReq};
#[cfg(test)]
pub(crate) use plan::{evaluate_plan_json, PG_AGENT_PLAN_RELS_SQL};
use policy::{check_explain, check_read, check_read_with_kind, refuse, REFUSE_CONN_VISIBLE};
pub use policy::{
    AgentLimits, AGENT_HOST_GRACE, AGENT_MAX_BYTES, AGENT_MAX_CELL_BYTES, AGENT_MAX_CONCURRENT, AGENT_MAX_ROWS, AGENT_MAX_SQL_BYTES,
    AGENT_STATEMENT_TIMEOUT,
};
pub use redact::AgentTextMask;
/// Masks text for an agent (host secret mask, `fugue-secrets`, and credential-hash shapes).
pub fn mask_agent_text(text: &str, host_mask: Option<&AgentTextMask>) -> String {
    redact::mask_text(text, host_mask)
}
/// Replaces string literals, number literals, and comments for another session's history entry.
pub fn redact_agent_literals(sql: &str, engine: Engine) -> (String, bool) {
    let dialect = match engine {
        Engine::Postgres => fugue_sqlclassify::Dialect::Postgres,
        Engine::MySql => fugue_sqlclassify::Dialect::MySql,
    };
    fugue_sqlclassify::redact_literals(sql, dialect)
}
#[cfg(test)]
pub(crate) use redact::{agent_pattern_valid, cut_masked_cell, mask_credential_hashes, sensitive_mask};
#[cfg(test)]
pub(crate) use role::PG_AGENT_ROLE_SQL;
pub use schema::{AgentSchemaData, AgentSchemaReq, AgentSchemaResult};
#[cfg(test)]
pub(crate) use schema_mask::{mask_ddl, mask_table_desc};
pub(crate) use schema_mask::{unescape_sql_backslash, unescape_sql_single};
#[cfg(test)]
pub(crate) use sources::AgentColumnSource;
pub use test_conn::{AgentTestResult, AgentTestStep};

use crate::model::{Connection, Engine, Listed, Listing, ScopeKind};
use crate::service::Database;

/// What an agent may see of a database connection (never host, port, user, database, SSH, or comment).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentConnection {
    pub id: String,
    pub name: String,
    pub engine: Engine,
    pub env_label: String,
    pub global: bool,
}

/// Result column metadata as returned to an agent. `Debug` omits server-supplied column names.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentColumn {
    pub name: String,
    pub type_name: String,
}

impl fmt::Debug for AgentColumn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentColumn").field("name_len", &self.name.len()).field("type_len", &self.type_name.len()).finish()
    }
}

/// Statement error returned to an agent. `Debug` omits the server message.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentError {
    pub code: Code,
    pub sql_state: String,
    pub message: String,
}

impl fmt::Debug for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentError").field("code", &self.code).field("sql_state", &self.sql_state).finish_non_exhaustive()
    }
}

/// Result of one agent database statement. `Debug` omits row text, notices, and error text.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct AgentResult {
    pub columns: Vec<AgentColumn>,
    pub rows: Vec<Vec<Option<String>>>,
    pub truncated: bool,
    /// Total rows when the whole result was read; `-1` when cut short or failed.
    pub total_rows: i64,
    pub rows_affected: i64,
    pub has_rows_affected: bool,
    pub notices: Vec<String>,
    pub role_note: Option<String>,
    pub note: Option<String>,
    pub error: Option<AgentError>,
}

impl fmt::Debug for AgentResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentResult")
            .field("cols_len", &self.columns.len())
            .field("rows_len", &self.rows.len())
            .field("truncated", &self.truncated)
            .field("total_rows", &self.total_rows)
            .field("has_error", &self.error.is_some())
            .finish_non_exhaustive()
    }
}

/// Request for [`Database::agent_query`] or [`Database::agent_explain`].
pub struct AgentCall<'a> {
    pub conn: &'a Connection,
    pub workspace_id: &'a str,
    pub session_id: &'a str,
    pub sql: &'a str,
    pub limits: AgentLimits,
    pub mask: Option<AgentTextMask>,
    pub cancel: CancellationToken,
}

impl Database {
    /// Lists the connections visible from `workspace_id` (global plus that workspace) with only
    /// agent-safe fields. Refuses empty workspace or locked vault.
    pub async fn agent_connections(&self, workspace_id: &str) -> Result<Vec<AgentConnection>, Error> {
        if workspace_id.trim().is_empty() {
            return Err(refuse("the session is not bound to a workspace"));
        }
        self.require_unlocked()?;
        let listing = self.list(workspace_id).await?;
        let entries = match listing {
            Listing::Full(entries) => entries,
            Listing::Withheld(_) => return Err(Error::new(Code::FailedPrecondition, "vault is locked")),
        };
        let mut out = Vec::with_capacity(entries.len());
        for entry in entries {
            if let Listed::Open(c) = entry {
                out.push(AgentConnection {
                    id: c.id,
                    name: c.settings.name,
                    engine: c.engine,
                    env_label: c.settings.env_label,
                    global: c.scope.kind == ScopeKind::Global,
                });
            }
        }
        Ok(out)
    }

    /// Resolves a connection by id or by a name that is unique among those visible to
    /// `workspace_id`. Not found, invisible, and ambiguous share one fixed refusal.
    pub async fn agent_resolve_connection(&self, workspace_id: &str, reference: &str) -> Result<Connection, Error> {
        if reference.is_empty() {
            return Err(refuse(REFUSE_CONN_VISIBLE));
        }
        let visible = self.agent_connections(workspace_id).await?;
        let mut found_id: Option<String> = None;
        let mut name_hits = 0usize;
        for c in &visible {
            if c.id == reference {
                found_id = Some(c.id.clone());
                name_hits = 1;
                break;
            }
            if c.name == reference {
                found_id = Some(c.id.clone());
                name_hits += 1;
            }
        }
        let Some(id) = found_id.filter(|_| name_hits == 1) else {
            return Err(refuse(REFUSE_CONN_VISIBLE));
        };
        self.get(&id, workspace_id).await.map_err(|_| refuse(REFUSE_CONN_VISIBLE))
    }

    /// Pure preparation check for `fugue_db_query` (layers 1–3, no side effects).
    pub fn agent_prepare_query(conn: &Connection, sql: &str) -> Result<String, Error> {
        check_read(sql, conn.engine)
    }

    /// Pure preparation check for `fugue_db_explain` (layers 1–3, no side effects).
    pub fn agent_prepare_explain(conn: &Connection, sql: &str) -> Result<String, Error> {
        check_explain(sql, conn.engine)
    }

    /// Runs an already-prepared read statement on a fresh dedicated connection.
    pub async fn agent_query(self: &Arc<Self>, call: AgentCall<'_>) -> Result<AgentResult, Error> {
        let (sql, is_show) = check_read_with_kind(call.sql, call.conn.engine)?;
        let req = AgentExecReq {
            conn: call.conn,
            workspace_id: call.workspace_id,
            session_id: call.session_id,
            sql: &sql,
            explain: false,
            is_show,
            limits: call.limits,
            mask: call.mask,
            cancel: call.cancel,
        };
        exec_agent_pg(self, req).await
    }

    /// Runs an already-prepared `EXPLAIN` (no options) on a fresh dedicated connection.
    pub async fn agent_explain(self: &Arc<Self>, call: AgentCall<'_>) -> Result<AgentResult, Error> {
        let sql = check_explain(call.sql, call.conn.engine)?;
        let req = AgentExecReq {
            conn: call.conn,
            workspace_id: call.workspace_id,
            session_id: call.session_id,
            sql: &sql,
            explain: true,
            is_show: false,
            limits: call.limits,
            mask: call.mask,
            cancel: call.cancel,
        };
        exec_agent_pg(self, req).await
    }

    /// Executes `sql` directly inside the agent's `BEGIN READ ONLY` layer, bypassing the
    /// classifier. Exists solely for DBA-E03 tests proving the database enforces read-only itself.
    #[cfg(test)]
    pub(crate) async fn agent_run_unchecked_read_only(self: &Arc<Self>, call: AgentCall<'_>) -> Result<AgentResult, Error> {
        let req = AgentExecReq {
            conn: call.conn,
            workspace_id: call.workspace_id,
            session_id: call.session_id,
            sql: call.sql,
            explain: false,
            is_show: false,
            limits: call.limits,
            mask: call.mask,
            cancel: call.cancel,
        };
        exec_agent_pg(self, req).await
    }
}

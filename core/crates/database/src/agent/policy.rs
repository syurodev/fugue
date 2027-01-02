//! Layer 1–3 SQL checks and default limits for agent database read calls (database.mdx §9).

use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_sqlclassify::{denied, split, Dialect, Kind, Statement};

use crate::model::Engine;

/// Largest SQL statement an agent may send (64 KiB).
pub const AGENT_MAX_SQL_BYTES: usize = 64 * 1024;
/// Maximum rows returned to an agent for one statement.
pub const AGENT_MAX_ROWS: usize = 200;
/// Maximum data bytes returned to an agent as JSON (32 KiB).
pub const AGENT_MAX_BYTES: usize = 32 * 1024;
/// Maximum bytes kept for a single cell after masking (4 KiB).
pub const AGENT_MAX_CELL_BYTES: usize = 4 * 1024;
/// Statement timeout applied on the server for agent calls.
pub const AGENT_STATEMENT_TIMEOUT: Duration = Duration::from_secs(30);
/// Extra grace added to [`AGENT_STATEMENT_TIMEOUT`] for the host deadline.
pub const AGENT_HOST_GRACE: Duration = Duration::from_secs(10);
/// Maximum concurrent agent database connections open across the host.
pub const AGENT_MAX_CONCURRENT: usize = 8;
/// Maximum bytes kept for a redacted server error message.
pub(crate) const AGENT_MAX_MESSAGE_BYTES: usize = 1024;
/// Maximum bytes allowed for rollback / portal close on an agent connection.
pub(crate) const AGENT_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
/// Maximum rows requested per portal batch.
pub(crate) const AGENT_BATCH_MAX_ROWS: usize = 50;

pub(crate) const REFUSE_MYSQL: &str = "MySQL is not supported yet for agent database tools";
pub(crate) const REFUSE_UNTRUSTED: &str =
    "the connection's character set or string rules are not ones Fugue can read SQL under, so no statement is run";
pub(crate) const REFUSE_LOCKED_OR_ENDED: &str = "the vault locked or the session ended before the result could be returned";
pub(crate) const REFUSE_CONN_CHANGED: &str = "the connection changed before the result could be returned";
pub(crate) const REFUSE_CONN_VISIBLE: &str =
    "no connection of that name or id is visible to this session, or the name is ambiguous; use an id from fugue_db_connections";
pub(crate) const REFUSE_SENSITIVE_ERROR: &str =
    "the statement failed; the server's text is withheld because this connection has sensitive columns";

/// Per-call execution limits. Production uses [`AgentLimits::default`]; tests may lower them.
#[derive(Clone, Copy, Debug)]
pub struct AgentLimits {
    pub timeout: Duration,
    pub host_grace: Duration,
    pub rows: usize,
    pub bytes: usize,
    pub cell_bytes: usize,
}

impl Default for AgentLimits {
    fn default() -> Self {
        Self {
            timeout: AGENT_STATEMENT_TIMEOUT,
            host_grace: AGENT_HOST_GRACE,
            rows: AGENT_MAX_ROWS,
            bytes: AGENT_MAX_BYTES,
            cell_bytes: AGENT_MAX_CELL_BYTES,
        }
    }
}

pub(crate) fn refuse(message: impl Into<String>) -> Error {
    Error::new(Code::DatabaseAgentRefused, message)
}

fn read_verb(verb: &str) -> bool {
    matches!(verb, "SELECT" | "WITH" | "TABLE" | "VALUES" | "SHOW")
}

fn explain_verb(verb: &str) -> bool {
    matches!(verb, "SELECT" | "WITH" | "TABLE" | "VALUES")
}

fn check_read_stmt(sql: &str, engine: Engine) -> Result<Statement<'_>, Error> {
    if engine != Engine::Postgres {
        return Err(refuse(REFUSE_MYSQL));
    }
    if sql.len() > AGENT_MAX_SQL_BYTES {
        return Err(refuse("the statement is too large"));
    }
    if sql.as_bytes().contains(&0) {
        return Err(refuse("the statement is not valid text"));
    }
    let stmts = split(sql, Dialect::Postgres);
    if stmts.len() != 1 {
        return Err(refuse("exactly one statement is allowed"));
    }
    let st = stmts.into_iter().next().ok_or_else(|| refuse("exactly one statement is allowed"))?;
    if st.kind == Kind::Unknown {
        return Err(refuse(
            "the statement could not be classified, so it is refused (SET, PREPARE, EXECUTE, CALL, DO and the like are never run)",
        ));
    }
    if st.kind != Kind::Read || !read_verb(&st.verb) {
        return Err(refuse("only a read statement (SELECT, WITH, TABLE, VALUES, SHOW) is allowed here"));
    }
    if let Some(name) = denied(st.text, Dialect::Postgres) {
        return Err(refuse(format!("the statement uses {name}, which the agent tools never allow")));
    }
    Ok(st)
}

/// Applies layers 1–3 for `fugue_db_query` and returns `(sql, is_show)`.
pub(crate) fn check_read_with_kind(sql: &str, engine: Engine) -> Result<(String, bool), Error> {
    let st = check_read_stmt(sql, engine)?;
    Ok((st.text.to_owned(), st.verb == "SHOW"))
}

/// Applies layers 1–3 for `fugue_db_query` and returns the statement text to run.
pub(crate) fn check_read(sql: &str, engine: Engine) -> Result<String, Error> {
    Ok(check_read_with_kind(sql, engine)?.0)
}

/// Applies layers 1–3 for `fugue_db_explain`, rejects parenthesized or non-explainable verbs,
/// and prepends `EXPLAIN ` with no options.
pub(crate) fn check_explain(sql: &str, engine: Engine) -> Result<String, Error> {
    let st = check_read_stmt(sql, engine)?;
    if st.parenthesized || !explain_verb(&st.verb) {
        return Err(refuse("the statement cannot be explained here; give a plain SELECT, WITH, TABLE or VALUES statement without options"));
    }
    Ok(format!("EXPLAIN {}", st.text))
}

//! `Database::list_databases`, name filtering, and the `BeforeReply`/`AfterReply` error split.

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};

use crate::connect::{connect_message, RawConn};
use crate::mysql;
use crate::pg;
use crate::pool::CheckedOut;
use crate::scrub;
use crate::service::Database;
use crate::testconn::CONNECT_TIMEOUT;
use crate::transport::WireErr;

/// Maximum number of database rows read from a server for `ListDatabases`.
pub const MAX_DATABASE_NAMES: usize = 10_000;
/// Maximum byte length of a database name returned by `ListDatabases`.
pub const MAX_DATABASE_NAME_BYTES: usize = 256;

pub(crate) const PG_LIST_DATABASES_SQL: &str = "SELECT datname FROM pg_database WHERE datallowconn AND NOT datistemplate ORDER BY datname";
pub(crate) const MYSQL_LIST_DATABASES_SQL: &str = "SELECT schema_name FROM information_schema.schemata ORDER BY schema_name";

/// Distinguishes a failure before the server sent any reply byte (safe to retry once on a fresh
/// connection for catalog reads) from any error after a reply started.
pub(crate) enum ListErr {
    BeforeReply(WireErr),
    AfterReply(WireErr),
}

impl ListErr {
    pub(crate) fn into_wire(self) -> WireErr {
        match self {
            Self::BeforeReply(w) | Self::AfterReply(w) => w,
        }
    }
}

/// Validates a database name returned by the server. Unlike the Go host (which cleans or cuts the
/// name), any name that cleaning or cutting would change is dropped because it cannot be connected to.
pub(crate) fn accept_database_name(raw: &[u8]) -> Option<String> {
    let s = std::str::from_utf8(raw).ok()?;
    if s.len() > MAX_DATABASE_NAME_BYTES || scrub::has_hidden(s) {
        return None;
    }
    Some(s.to_owned())
}

fn list_error(code: Code) -> Error {
    Error::new(code, connect_message(code))
}

async fn run_list(checked: &mut CheckedOut, password: &[u8]) -> Result<(Vec<String>, bool), ListErr> {
    let Some(conn) = checked.conn_mut() else {
        return Err(ListErr::BeforeReply(WireErr::new(crate::testconn::TestStep::Query, Code::DatabaseUnreachable)));
    };
    match &mut conn.raw {
        RawConn::Postgres { stream } => pg::list_databases(stream, password).await,
        RawConn::MySql { io, deprecate_eof } => mysql::query::list_databases(io, *deprecate_eof, password).await,
    }
}

impl Database {
    /// Lists the databases the connection's user can connect to, through the connection's pool.
    /// Every call checks that the vault is unlocked and that `workspace_id` sees the connection.
    /// A reused connection that fails before any reply is dropped and retried once on a fresh one.
    pub async fn list_databases(self: &Arc<Self>, id: &str, workspace_id: &str) -> Result<Vec<String>, Error> {
        let lease = self.acquire(id, workspace_id).await?;
        let cancel = lease.cancelled();
        let handle = lease.handle();
        let work = async move {
            let mut checked = handle.checkout(false).await?;
            let reused = checked.reused();
            let password = handle.password();
            match run_list(&mut checked, password).await {
                Ok((names, true)) => {
                    checked.return_to_pool();
                    Ok(names)
                }
                Ok((names, false)) => {
                    // Hit the 10,000-row cap: drop the connection instead of draining.
                    drop(checked);
                    Ok(names)
                }
                Err(ListErr::BeforeReply(_)) if reused => {
                    drop(checked);
                    let mut fresh = handle.checkout(true).await?;
                    match run_list(&mut fresh, password).await {
                        Ok((names, true)) => {
                            fresh.return_to_pool();
                            Ok(names)
                        }
                        Ok((names, false)) => {
                            drop(fresh);
                            Ok(names)
                        }
                        Err(err) => {
                            drop(fresh);
                            Err(list_error(err.into_wire().code))
                        }
                    }
                }
                Err(err) => {
                    drop(checked);
                    Err(list_error(err.into_wire().code))
                }
            }
        };
        tokio::select! {
            res = tokio::time::timeout(CONNECT_TIMEOUT, work) => {
                match res {
                    Ok(inner) => inner,
                    Err(_) => Err(list_error(Code::DatabaseTimeout)),
                }
            }
            () = cancel => Err(crate::service::locked()),
        }
    }
}

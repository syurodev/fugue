//! Host-level `fugue_db_schema` API for agents.
//!
//! Always validates connection visibility, refuses MySQL, runs the DBA-09 role check on a fresh
//! dedicated connection (even on cache hits), executes the hardened catalog reads from `catalog/`,
//! withholds fields already truncated before masking, SQL-redacts defaults/indexes/DDL (plus literal
//! replacement on sensitive connections), and cancels the server backend on timeout/cancel/save.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::errcode::{Code, Error};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::exec::{ensure_conn_unchanged, finish_conn, refuse_if_cancelled};
use super::policy::{
    refuse, AgentLimits, AGENT_CLOSE_TIMEOUT, REFUSE_CONN_CHANGED, REFUSE_LOCKED_OR_ENDED, REFUSE_MYSQL, REFUSE_UNTRUSTED,
};
use super::redact::AgentTextMask;
use super::role::check_pg_role;
use super::schema_mask::{mask_ddl, mask_object_list, mask_schema_list, mask_table_desc};
use crate::catalog::{Ddl, ObjectList, SchemaList, TableDescription};
use crate::connect::RawConn;
use crate::model::{Connection, Engine};
use crate::pg;
use crate::pool::{DedicatedSpec, Lease};
use crate::service::Database;

/// Request for [`Database::agent_schema`].
pub struct AgentSchemaReq<'a> {
    pub conn_id: &'a str,
    pub workspace_id: &'a str,
    pub schema: Option<&'a str>,
    pub table: Option<&'a str>,
    pub ddl: bool,
    pub refresh: bool,
    pub limits: AgentLimits,
    pub mask: Option<AgentTextMask>,
    pub cancel: CancellationToken,
}

/// Masked catalog payload returned by [`Database::agent_schema`].
#[derive(Clone, PartialEq, Eq)]
pub enum AgentSchemaData {
    Schemas(SchemaList),
    Objects(ObjectList),
    Table { description: Box<TableDescription>, ddl: Option<Ddl> },
}

/// Result of [`Database::agent_schema`]. `Debug` omits server-supplied names and definitions.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentSchemaResult {
    pub data: AgentSchemaData,
    pub role_note: Option<String>,
}

impl fmt::Debug for AgentSchemaResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match &self.data {
            AgentSchemaData::Schemas(_) => "schemas",
            AgentSchemaData::Objects(_) => "objects",
            AgentSchemaData::Table { ddl, .. } => {
                if ddl.is_some() {
                    "table_ddl"
                } else {
                    "table"
                }
            }
        };
        f.debug_struct("AgentSchemaResult").field("kind", &kind).field("has_role_note", &self.role_note.is_some()).finish()
    }
}

struct ActiveRoleBackend {
    spec: DedicatedSpec,
    pid: i32,
    secret: i32,
    has_key: bool,
}

async fn send_role_cancel(active: &Mutex<Option<ActiveRoleBackend>>) {
    let maybe = active.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(b) = maybe {
        if b.has_key {
            let _ = tokio::time::timeout(
                AGENT_CLOSE_TIMEOUT,
                pg::send_cancel_request(b.spec.ssh.as_deref(), &b.spec.conn, b.spec.tls_cfg, b.pid, b.secret),
            )
            .await;
        }
    }
}

async fn role_check_fresh(
    lease: &Lease,
    conn: &Connection,
    cancel: &CancellationToken,
    active: &Mutex<Option<ActiveRoleBackend>>,
) -> Result<Option<String>, Error> {
    let (db_conn, spec) = lease.handle().open_dedicated(cancel).await?;
    let (mut stream, mut state, forward) = match db_conn.raw {
        RawConn::Postgres { stream, state } => (stream, state, db_conn.forward),
        RawConn::MySql { .. } => return Err(refuse(REFUSE_MYSQL)),
    };
    *active.lock().unwrap_or_else(PoisonError::into_inner) =
        Some(ActiveRoleBackend { spec, pid: state.process_id, secret: state.secret_key, has_key: state.has_backend_key });
    if !state.is_trusted() {
        *active.lock().unwrap_or_else(PoisonError::into_inner) = None;
        finish_conn(stream, false, forward).await;
        return Err(refuse(REFUSE_UNTRUSTED));
    }
    let res = tokio::select! {
        r = check_pg_role(&mut stream, &mut state, &conn.settings.env_label) => r,
        () = cancel.cancelled() => {
            send_role_cancel(active).await;
            return Err(refuse(REFUSE_LOCKED_OR_ENDED));
        }
    };
    *active.lock().unwrap_or_else(PoisonError::into_inner) = None;
    finish_conn(stream, state.tx_status != b'I', forward).await;
    res
}

async fn run_schema_on_lease(
    db: &Arc<Database>,
    lease: &Lease,
    req: &AgentSchemaReq<'_>,
    op_cancel: &CancellationToken,
    active_role: &Mutex<Option<ActiveRoleBackend>>,
) -> Result<(AgentSchemaData, Option<String>, Connection), Error> {
    let conn = lease.handle().conn().clone();
    if conn.engine != Engine::Postgres {
        return Err(refuse(REFUSE_MYSQL));
    }
    let role_note = role_check_fresh(lease, &conn, op_cancel, active_role).await?;
    let schema = req.schema.filter(|s| !s.is_empty());
    let table = req.table.filter(|t| !t.is_empty());
    if table.is_some() && schema.is_none() {
        return Err(Error::new(Code::InvalidArgument, "schema is required when table is set"));
    }
    if req.refresh {
        db.refresh_schema(&conn.id, req.workspace_id, "", schema.unwrap_or("")).await?;
    }
    let mask = req.mask.as_ref();
    let has_patterns = !conn.settings.sensitive_columns.is_empty();
    let data = match (schema, table) {
        (None, None) => {
            let mut list = db.list_schemas_cancellable(&conn.id, req.workspace_id, op_cancel).await?;
            mask_schema_list(&mut list, mask);
            AgentSchemaData::Schemas(list)
        }
        (Some(s), None) => {
            let mut list = db.list_objects_cancellable(&conn.id, req.workspace_id, s, op_cancel).await?;
            mask_object_list(&mut list, mask);
            AgentSchemaData::Objects(list)
        }
        (Some(s), Some(t)) => {
            let mut desc = db.describe_table_cancellable(&conn.id, req.workspace_id, s, t, op_cancel).await?;
            mask_table_desc(&mut desc, mask, has_patterns);
            let ddl = if req.ddl {
                let mut d = db.table_ddl_cancellable(&conn.id, req.workspace_id, s, t, op_cancel).await?;
                mask_ddl(&mut d, mask, has_patterns);
                Some(d)
            } else {
                None
            };
            AgentSchemaData::Table { description: Box::new(desc), ddl }
        }
        (None, Some(_)) => unreachable!(),
    };
    Ok((data, role_note, conn))
}

fn spawn_deadline_watcher(
    deadline: Instant,
    epoch_cancel: &CancellationToken,
    caller_cancel: &CancellationToken,
    op_cancel: &CancellationToken,
) -> (Arc<std::sync::atomic::AtomicBool>, tokio::task::JoinHandle<()>) {
    let timed_out = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (w_tok, w_epoch, w_req, w_to) = (op_cancel.clone(), epoch_cancel.clone(), caller_cancel.clone(), Arc::clone(&timed_out));
    let watcher = tokio::spawn(async move {
        tokio::select! {
            () = tokio::time::sleep_until(deadline) => w_to.store(true, std::sync::atomic::Ordering::Release),
            () = w_epoch.cancelled() => {}
            () = w_req.cancelled() => {}
        }
        w_tok.cancel();
    });
    (timed_out, watcher)
}

fn spawn_lease_watcher(lease: &Lease, op_cancel: &CancellationToken) -> tokio::task::JoinHandle<()> {
    let handle = lease.handle();
    let tok = op_cancel.clone();
    tokio::spawn(async move {
        handle.cancelled().await;
        tok.cancel();
    })
}

async fn acquire_cancellable(db: &Arc<Database>, conn_id: &str, workspace_id: &str, op_cancel: &CancellationToken) -> Result<Lease, Error> {
    tokio::select! {
        biased;
        () = op_cancel.cancelled() => Err(refuse(REFUSE_LOCKED_OR_ENDED)),
        res = db.acquire(conn_id, workspace_id) => res,
    }
}

fn map_op_err(
    err: Error,
    lease_cancelled: bool,
    epoch_cancel: &CancellationToken,
    caller_cancel: &CancellationToken,
    timed_out: &Arc<std::sync::atomic::AtomicBool>,
    timeout_msg: &'static str,
) -> Error {
    if epoch_cancel.is_cancelled() || caller_cancel.is_cancelled() {
        return refuse(REFUSE_LOCKED_OR_ENDED);
    }
    if timed_out.load(std::sync::atomic::Ordering::Acquire) {
        return Error::new(Code::DatabaseTimeout, timeout_msg);
    }
    if lease_cancelled {
        return refuse(REFUSE_CONN_CHANGED);
    }
    err
}

impl Database {
    /// Runs `fugue_db_schema` for an agent with role check (including on cache hits), masking
    /// and literal replacement on sensitive connections, and `CancelRequest` on cancel/timeout/save.
    pub async fn agent_schema(self: &Arc<Self>, req: AgentSchemaReq<'_>) -> Result<AgentSchemaResult, Error> {
        let _permit = Arc::clone(&self.agent_slots)
            .try_acquire_owned()
            .map_err(|_| Error::new(Code::Unavailable, "too many agent database calls are running"))?;
        let epoch_cancel = self.pools.epoch_cancel();
        let op_cancel = req.cancel.child_token();
        let deadline = Instant::now() + req.limits.timeout.saturating_add(req.limits.host_grace);
        let active_role: Mutex<Option<ActiveRoleBackend>> = Mutex::new(None);
        let (timed_out, watcher) = spawn_deadline_watcher(deadline, &epoch_cancel, &req.cancel, &op_cancel);
        let mut lease_cancelled = false;
        let work_res = match acquire_cancellable(self, req.conn_id, req.workspace_id, &op_cancel).await {
            Ok(lease) => {
                let lw = spawn_lease_watcher(&lease, &op_cancel);
                let inner = run_schema_on_lease(self, &lease, &req, &op_cancel, &active_role).await;
                lw.abort();
                lease_cancelled = lease.handle().is_cancelled();
                inner
            }
            Err(err) => Err(err),
        };
        watcher.abort();
        if work_res.is_err() {
            op_cancel.cancel();
            send_role_cancel(&active_role).await;
        }
        match work_res {
            Ok((data, role_note, used_conn)) => {
                refuse_if_cancelled(lease_cancelled, &epoch_cancel, &req.cancel)?;
                ensure_conn_unchanged(self, &used_conn, req.workspace_id, &epoch_cancel, &req.cancel).await?;
                Ok(AgentSchemaResult { data, role_note })
            }
            Err(err) => {
                Err(map_op_err(err, lease_cancelled, &epoch_cancel, &req.cancel, &timed_out, "reading the database schema timed out"))
            }
        }
    }

    /// Runs only the DBA-09 role check on a fresh dedicated connection under one deadline and
    /// cancel select (vault lock, session end, connection save). Used before `fugue_db_history`.
    pub async fn agent_role_check(
        self: &Arc<Self>,
        conn_id: &str,
        workspace_id: &str,
        limits: AgentLimits,
        cancel: CancellationToken,
    ) -> Result<Option<String>, Error> {
        let _permit = Arc::clone(&self.agent_slots)
            .try_acquire_owned()
            .map_err(|_| Error::new(Code::Unavailable, "too many agent database calls are running"))?;
        let epoch_cancel = self.pools.epoch_cancel();
        let op_cancel = cancel.child_token();
        let deadline = Instant::now() + limits.timeout.saturating_add(limits.host_grace);
        let active_role: Mutex<Option<ActiveRoleBackend>> = Mutex::new(None);
        let (timed_out, watcher) = spawn_deadline_watcher(deadline, &epoch_cancel, &cancel, &op_cancel);
        let mut lease_cancelled = false;
        let work_res = match acquire_cancellable(self, conn_id, workspace_id, &op_cancel).await {
            Ok(lease) => {
                let conn = lease.handle().conn().clone();
                let lw = spawn_lease_watcher(&lease, &op_cancel);
                let inner = if conn.engine != Engine::Postgres {
                    Err(refuse(REFUSE_MYSQL))
                } else {
                    role_check_fresh(&lease, &conn, &op_cancel, &active_role).await
                };
                lw.abort();
                lease_cancelled = lease.handle().is_cancelled();
                inner
            }
            Err(err) => Err(err),
        };
        watcher.abort();
        if work_res.is_err() {
            op_cancel.cancel();
            send_role_cancel(&active_role).await;
        }
        match work_res {
            Ok(note) => {
                refuse_if_cancelled(lease_cancelled, &epoch_cancel, &cancel)?;
                Ok(note)
            }
            Err(err) => Err(map_op_err(err, lease_cancelled, &epoch_cancel, &cancel, &timed_out, "checking the database role timed out")),
        }
    }
}

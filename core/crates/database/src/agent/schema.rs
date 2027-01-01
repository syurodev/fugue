//! Host-level `fugue_db_schema` API for agents.
//!
//! Always validates connection visibility, refuses MySQL, runs the DBA-09 role check on a fresh
//! dedicated connection (even on cache hits), executes the hardened catalog reads from `catalog/`,
//! withholds fields already truncated before masking, SQL-redacts defaults/indexes/DDL (plus literal
//! replacement on sensitive connections), and cancels the server backend on timeout/cancel/save.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::errcode::{Code, Error};
use fugue_sqlclassify::{redact, redact_literals, Dialect};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::exec::{finish_conn, refuse_if_cancelled};
use super::policy::{
    refuse, AgentLimits, AGENT_CLOSE_TIMEOUT, REFUSE_CONN_CHANGED, REFUSE_LOCKED_OR_ENDED, REFUSE_MYSQL, REFUSE_UNTRUSTED,
};
use super::redact::{mask_text, AgentTextMask};
use super::role::check_pg_role;
use crate::catalog::{Ddl, Ident, ObjectList, SchemaList, TableDescription, Warning};
use crate::connect::RawConn;
use crate::model::{Connection, Engine};
use crate::pg;
use crate::pool::{DedicatedSpec, Lease};
use crate::service::Database;

const WITHHELD_TRUNCATED: &str = "[withheld: truncated before masking]";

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

fn looks_secret(text: &str) -> bool {
    !fugue_secrets::find(text).is_empty()
}

fn mask_sql(text: &str, host_mask: Option<&AgentTextMask>, has_patterns: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    let lit_masked = if has_patterns { redact_literals(text, Dialect::Postgres).0 } else { text.to_owned() };
    let sql_masked = redact(&lit_masked, Dialect::Postgres, &looks_secret);
    mask_text(&sql_masked, host_mask)
}

fn mask_maybe_trunc(text: &str, truncated: bool, mask: Option<&AgentTextMask>) -> String {
    if truncated {
        WITHHELD_TRUNCATED.to_owned()
    } else {
        mask_text(text, mask)
    }
}

fn mask_sql_maybe_trunc(text: &str, truncated: bool, mask: Option<&AgentTextMask>, has_patterns: bool) -> String {
    if truncated {
        WITHHELD_TRUNCATED.to_owned()
    } else {
        mask_sql(text, mask, has_patterns)
    }
}

fn mask_ident(id: &mut Ident, mask: Option<&AgentTextMask>) {
    id.name = mask_text(&id.name, mask);
    id.display = mask_text(&id.display, mask);
}

fn mask_warnings(warnings: &mut [Warning], mask: Option<&AgentTextMask>) {
    for w in warnings {
        w.schema = mask_text(&w.schema, mask);
        w.object = mask_text(&w.object, mask);
    }
}

fn mask_schema_list(list: &mut SchemaList, mask: Option<&AgentTextMask>) {
    list.database = mask_text(&list.database, mask);
    for s in &mut list.schemas {
        mask_ident(&mut s.name, mask);
        s.comment = mask_maybe_trunc(&s.comment, s.comment_truncated, mask);
    }
    mask_warnings(&mut list.warnings, mask);
}

fn mask_object_list(list: &mut ObjectList, mask: Option<&AgentTextMask>) {
    mask_ident(&mut list.schema, mask);
    for obj in &mut list.objects {
        mask_ident(&mut obj.name, mask);
    }
    mask_warnings(&mut list.warnings, mask);
}

fn mask_table_desc(desc: &mut TableDescription, mask: Option<&AgentTextMask>, has_patterns: bool) {
    mask_ident(&mut desc.schema, mask);
    mask_ident(&mut desc.name, mask);
    desc.comment = mask_maybe_trunc(&desc.comment, desc.comment_truncated, mask);
    for col in &mut desc.columns {
        mask_ident(&mut col.name, mask);
        col.col_type = mask_text(&col.col_type, mask);
        col.default_expression = mask_sql_maybe_trunc(&col.default_expression, col.default_truncated, mask, has_patterns);
        col.comment = mask_maybe_trunc(&col.comment, col.comment_truncated, mask);
    }
    if let Some(pk) = &mut desc.primary_key {
        pk.name = mask_text(&pk.name, mask);
        for c in &mut pk.columns {
            mask_ident(c, mask);
        }
    }
    for uk in &mut desc.unique_keys {
        uk.name = mask_text(&uk.name, mask);
        for c in &mut uk.columns {
            mask_ident(c, mask);
        }
    }
    for ix in &mut desc.indexes {
        ix.name = mask_text(&ix.name, mask);
        ix.method = mask_text(&ix.method, mask);
        for (i, c) in ix.columns.iter_mut().enumerate() {
            let cut = ix.columns_truncated.get(i).copied().unwrap_or(false);
            *c = mask_sql_maybe_trunc(c, cut, mask, has_patterns);
        }
        ix.definition = mask_sql_maybe_trunc(&ix.definition, ix.definition_truncated, mask, has_patterns);
    }
    for fk in desc.foreign_keys.iter_mut().chain(desc.referenced_by.iter_mut()) {
        fk.name = mask_text(&fk.name, mask);
        mask_ident(&mut fk.schema, mask);
        mask_ident(&mut fk.table, mask);
        mask_ident(&mut fk.ref_schema, mask);
        mask_ident(&mut fk.ref_table, mask);
        for c in fk.columns.iter_mut().chain(fk.ref_columns.iter_mut()) {
            mask_ident(c, mask);
        }
    }
    mask_warnings(&mut desc.warnings, mask);
}

fn mask_ddl(ddl: &mut Ddl, mask: Option<&AgentTextMask>, has_patterns: bool) {
    ddl.text = mask_sql(&ddl.text, mask, has_patterns);
    mask_warnings(&mut ddl.warnings, mask);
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
) -> Result<(AgentSchemaData, Option<String>), Error> {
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
    Ok((data, role_note))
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

impl Database {
    /// Runs `fugue_db_schema` for an agent with role check (including on cache hits), masking
    /// and literal replacement on sensitive connections, and `CancelRequest` on cancel/timeout.
    pub async fn agent_schema(self: &Arc<Self>, req: AgentSchemaReq<'_>) -> Result<AgentSchemaResult, Error> {
        let _permit = Arc::clone(&self.agent_slots)
            .try_acquire_owned()
            .map_err(|_| Error::new(Code::Unavailable, "too many agent database calls are running"))?;
        let epoch_cancel = self.pools.epoch_cancel();
        let op_cancel = req.cancel.child_token();
        let deadline = Instant::now() + req.limits.timeout.saturating_add(req.limits.host_grace);
        let active_role: Mutex<Option<ActiveRoleBackend>> = Mutex::new(None);
        let (timed_out, watcher) = spawn_deadline_watcher(deadline, &epoch_cancel, &req.cancel, &op_cancel);
        let work_res = async {
            let lease = self.acquire(req.conn_id, req.workspace_id).await?;
            let res = tokio::select! {
                inner = run_schema_on_lease(self, &lease, &req, &op_cancel, &active_role) => inner,
                () = lease.cancelled() => Err(refuse(REFUSE_CONN_CHANGED)),
            };
            let lease_cancelled = lease.handle().is_cancelled();
            res.map(|(data, role_note)| (data, role_note, lease_cancelled))
        }
        .await;
        watcher.abort();
        if work_res.is_err() {
            op_cancel.cancel();
            send_role_cancel(&active_role).await;
        }
        match work_res {
            Ok((data, role_note, lease_cancelled)) => {
                refuse_if_cancelled(lease_cancelled, &epoch_cancel, &req.cancel)?;
                Ok(AgentSchemaResult { data, role_note })
            }
            Err(err) => {
                if epoch_cancel.is_cancelled() || req.cancel.is_cancelled() {
                    return Err(refuse(REFUSE_LOCKED_OR_ENDED));
                }
                if timed_out.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(Error::new(Code::DatabaseTimeout, "reading the database schema timed out"));
                }
                Err(err)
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
        let work_res = async {
            let lease = self.acquire(conn_id, workspace_id).await?;
            let conn = lease.handle().conn().clone();
            if conn.engine != Engine::Postgres {
                return Err(refuse(REFUSE_MYSQL));
            }
            let res = tokio::select! {
                inner = role_check_fresh(&lease, &conn, &op_cancel, &active_role) => inner,
                () = lease.cancelled() => Err(refuse(REFUSE_CONN_CHANGED)),
            };
            let lease_cancelled = lease.handle().is_cancelled();
            res.map(|note| (note, lease_cancelled))
        }
        .await;
        watcher.abort();
        if work_res.is_err() {
            op_cancel.cancel();
            send_role_cancel(&active_role).await;
        }
        match work_res {
            Ok((note, lease_cancelled)) => {
                refuse_if_cancelled(lease_cancelled, &epoch_cancel, &cancel)?;
                Ok(note)
            }
            Err(err) => {
                if epoch_cancel.is_cancelled() || cancel.is_cancelled() {
                    return Err(refuse(REFUSE_LOCKED_OR_ENDED));
                }
                if timed_out.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(Error::new(Code::DatabaseTimeout, "checking the database role timed out"));
                }
                Err(err)
            }
        }
    }
}

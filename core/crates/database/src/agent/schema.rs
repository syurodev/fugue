//! Host-level `fugue_db_schema` API for agents.
//!
//! Always validates connection visibility, refuses MySQL, runs the DBA-09 role check on a fresh
//! dedicated connection (even on cache hits), executes the hardened catalog reads from `catalog/`,
//! masks all server text (and SQL-redacts defaults/indexes/DDL) before any cut, and enforces one
//! deadline and cancel select covering vault lock, session end, and connection save.

use std::fmt;
use std::sync::Arc;

use fugue_platform::errcode::Error;
use fugue_sqlclassify::{redact, Dialect};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::exec::{finish_conn, refuse_if_cancelled};
use super::policy::{refuse, AgentLimits, REFUSE_CONN_CHANGED, REFUSE_LOCKED_OR_ENDED, REFUSE_MYSQL, REFUSE_UNTRUSTED};
use super::redact::{mask_text, AgentTextMask};
use super::role::check_pg_role;
use crate::catalog::{Ddl, Ident, ObjectList, SchemaList, TableDescription, Warning};
use crate::connect::RawConn;
use crate::model::{Connection, Engine};
use crate::pool::Lease;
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

fn looks_secret(text: &str) -> bool {
    !fugue_secrets::find(text).is_empty()
}

fn mask_sql(text: &str, host_mask: Option<&AgentTextMask>) -> String {
    if text.is_empty() {
        return String::new();
    }
    let sql_masked = redact(text, Dialect::Postgres, &looks_secret);
    mask_text(&sql_masked, host_mask)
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
        s.comment = mask_text(&s.comment, mask);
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

fn mask_table_desc(desc: &mut TableDescription, mask: Option<&AgentTextMask>) {
    mask_ident(&mut desc.schema, mask);
    mask_ident(&mut desc.name, mask);
    desc.comment = mask_text(&desc.comment, mask);
    for col in &mut desc.columns {
        mask_ident(&mut col.name, mask);
        col.col_type = mask_text(&col.col_type, mask);
        col.default_expression = mask_sql(&col.default_expression, mask);
        col.comment = mask_text(&col.comment, mask);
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
        for c in &mut ix.columns {
            *c = mask_text(c, mask);
        }
        ix.definition = mask_sql(&ix.definition, mask);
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

fn mask_ddl(ddl: &mut Ddl, mask: Option<&AgentTextMask>) {
    ddl.text = mask_sql(&ddl.text, mask);
    mask_warnings(&mut ddl.warnings, mask);
}

async fn role_check_fresh(lease: &Lease, conn: &Connection, cancel: &CancellationToken) -> Result<Option<String>, Error> {
    let (db_conn, _) = lease.handle().open_dedicated(cancel).await?;
    let (mut stream, mut state, forward) = match db_conn.raw {
        RawConn::Postgres { stream, state } => (stream, state, db_conn.forward),
        RawConn::MySql { .. } => return Err(refuse(REFUSE_MYSQL)),
    };
    if !state.is_trusted() {
        finish_conn(stream, false, forward).await;
        return Err(refuse(REFUSE_UNTRUSTED));
    }
    let res = check_pg_role(&mut stream, &mut state, &conn.settings.env_label).await;
    finish_conn(stream, state.tx_status != b'I', forward).await;
    res
}

async fn run_schema_on_lease(
    db: &Arc<Database>,
    lease: &Lease,
    req: &AgentSchemaReq<'_>,
) -> Result<(AgentSchemaData, Option<String>), Error> {
    let conn = lease.handle().conn().clone();
    if conn.engine != Engine::Postgres {
        return Err(refuse(REFUSE_MYSQL));
    }
    // Always run the role check on a fresh connection before returning anything, cache hits included.
    let role_note = role_check_fresh(lease, &conn, &req.cancel).await?;
    let schema = req.schema.filter(|s| !s.is_empty());
    let table = req.table.filter(|t| !t.is_empty());
    if table.is_some() && schema.is_none() {
        return Err(Error::new(fugue_platform::errcode::Code::InvalidArgument, "schema is required when table is set"));
    }
    if req.refresh {
        db.refresh_schema(&conn.id, req.workspace_id, "", schema.unwrap_or("")).await?;
    }
    let mask = req.mask.as_ref();
    let data = match (schema, table) {
        (None, None) => {
            let mut list = db.list_schemas(&conn.id, req.workspace_id, "", false).await?;
            mask_schema_list(&mut list, mask);
            AgentSchemaData::Schemas(list)
        }
        (Some(s), None) => {
            let mut list = db.list_objects(&conn.id, req.workspace_id, "", s).await?;
            mask_object_list(&mut list, mask);
            AgentSchemaData::Objects(list)
        }
        (Some(s), Some(t)) => {
            let mut desc = db.describe_table(&conn.id, req.workspace_id, "", s, t).await?;
            mask_table_desc(&mut desc, mask);
            let ddl = if req.ddl {
                let mut d = db.table_ddl(&conn.id, req.workspace_id, "", s, t).await?;
                mask_ddl(&mut d, mask);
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

impl Database {
    /// Runs `fugue_db_schema` for an agent with role check (including on cache hits), masking
    /// before any cut, and unified deadline/cancel/save handling.
    pub async fn agent_schema(self: &Arc<Self>, req: AgentSchemaReq<'_>) -> Result<AgentSchemaResult, Error> {
        let _permit = Arc::clone(&self.agent_slots)
            .try_acquire_owned()
            .map_err(|_| Error::new(fugue_platform::errcode::Code::Unavailable, "too many agent database calls are running"))?;
        let epoch_cancel = self.pools.epoch_cancel();
        let deadline = Instant::now() + req.limits.timeout.saturating_add(req.limits.host_grace);
        let work = async {
            let lease = self.acquire(req.conn_id, req.workspace_id).await?;
            let res = tokio::select! {
                inner = run_schema_on_lease(self, &lease, &req) => inner,
                () = lease.cancelled() => Err(refuse(REFUSE_CONN_CHANGED)),
            };
            let lease_cancelled = lease.handle().is_cancelled();
            res.map(|(data, role_note)| (data, role_note, lease_cancelled))
        };
        let wait_res = tokio::select! {
            res = tokio::time::timeout_at(deadline, work) => match res {
                Ok(inner) => inner,
                Err(_) => Err(Error::new(fugue_platform::errcode::Code::DatabaseTimeout, "reading the database schema timed out")),
            },
            () = epoch_cancel.cancelled() => Err(refuse(REFUSE_LOCKED_OR_ENDED)),
            () = req.cancel.cancelled() => Err(refuse(REFUSE_LOCKED_OR_ENDED)),
        };
        match wait_res {
            Ok((data, role_note, lease_cancelled)) => {
                refuse_if_cancelled(lease_cancelled, &epoch_cancel, &req.cancel)?;
                Ok(AgentSchemaResult { data, role_note })
            }
            Err(err) => {
                if err.message() == REFUSE_CONN_CHANGED && (epoch_cancel.is_cancelled() || req.cancel.is_cancelled()) {
                    return Err(refuse(REFUSE_LOCKED_OR_ENDED));
                }
                Err(err)
            }
        }
    }

    /// Runs only the DBA-09 role check on a fresh dedicated connection under one deadline and
    /// cancel select (vault lock, session end, connection save). Used before `fugue_db_history`
    /// returns entries.
    pub async fn agent_role_check(
        self: &Arc<Self>,
        conn_id: &str,
        workspace_id: &str,
        limits: AgentLimits,
        cancel: CancellationToken,
    ) -> Result<Option<String>, Error> {
        let _permit = Arc::clone(&self.agent_slots)
            .try_acquire_owned()
            .map_err(|_| Error::new(fugue_platform::errcode::Code::Unavailable, "too many agent database calls are running"))?;
        let epoch_cancel = self.pools.epoch_cancel();
        let deadline = Instant::now() + limits.timeout.saturating_add(limits.host_grace);
        let work = async {
            let lease = self.acquire(conn_id, workspace_id).await?;
            let conn = lease.handle().conn().clone();
            if conn.engine != Engine::Postgres {
                return Err(refuse(REFUSE_MYSQL));
            }
            let res = tokio::select! {
                inner = role_check_fresh(&lease, &conn, &cancel) => inner,
                () = lease.cancelled() => Err(refuse(REFUSE_CONN_CHANGED)),
            };
            let lease_cancelled = lease.handle().is_cancelled();
            res.map(|note| (note, lease_cancelled))
        };
        let wait_res = tokio::select! {
            res = tokio::time::timeout_at(deadline, work) => match res {
                Ok(inner) => inner,
                Err(_) => Err(Error::new(fugue_platform::errcode::Code::DatabaseTimeout, "checking the database role timed out")),
            },
            () = epoch_cancel.cancelled() => Err(refuse(REFUSE_LOCKED_OR_ENDED)),
            () = cancel.cancelled() => Err(refuse(REFUSE_LOCKED_OR_ENDED)),
        };
        match wait_res {
            Ok((note, lease_cancelled)) => {
                refuse_if_cancelled(lease_cancelled, &epoch_cancel, &cancel)?;
                Ok(note)
            }
            Err(err) => {
                if err.message() == REFUSE_CONN_CHANGED && (epoch_cancel.is_cancelled() || cancel.is_cancelled()) {
                    return Err(refuse(REFUSE_LOCKED_OR_ENDED));
                }
                Err(err)
            }
        }
    }
}

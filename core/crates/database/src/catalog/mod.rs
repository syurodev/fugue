//! Host API functions for PostgreSQL schema introspection (`ListSchemas`, `ListObjects`,
//! `DescribeTable`, and `RefreshSchema`). Caller-agnostic: agent tools reuse these functions.

pub(crate) mod agent_api;
pub(crate) mod cache;
pub(crate) mod clean;
pub(crate) mod completion;
pub(crate) mod ddl;
pub(crate) mod ddl_build;
pub(crate) mod ddl_sql;
pub(crate) mod model;
pub(crate) mod pg_sql;
pub(crate) mod postgres;
pub(crate) mod raw;
pub(crate) mod sources;
pub(crate) mod text;

use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::errcode::{Code, Error};

use crate::connect::RawConn;
use crate::model::{Connection, Engine};
use crate::pg::params::{PgCatalogErr, PgTx};
use crate::pg::{self, PgSessionState};
use crate::pool::{CheckedOut, Lease, PoolHandle};
use crate::service::Database;
use crate::time::millis;

use cache::{CacheEpoch, CatalogKey, StoreStamp};
use clean::{clean_objects, clean_schemas, clean_table};
pub use completion::{Completion, CompletionColumn, CompletionSchema, CompletionTable, MAX_COMPLETION_BYTES, MAX_COMPLETION_COLUMNS};
pub use ddl::{Ddl, MAX_DDL_BYTES, WARN_DDL_UNSUPPORTED};
use model::catalog_unimplemented;
pub use model::{
    is_catalog_unimplemented, Column, FkDirection, ForeignKey, Ident, Index, Key, Object, ObjectKind, ObjectList, SchemaInfo, SchemaList,
    TableDescription, Warning, CATALOG_OUTER_TIMEOUT, MAX_CACHED_ITEM_BYTES, MAX_CACHED_TABLES, MAX_CATALOG_CACHE_BYTES,
    MAX_CATALOG_CACHE_ENTRIES, MAX_CATALOG_COMMENT_BYTES, MAX_CATALOG_NAME_BYTES, MAX_CATALOG_RESPONSE_BYTES, MAX_KEY_COLUMNS, MAX_OBJECTS,
    MAX_SCHEMAS, MAX_TABLE_COLUMNS, MAX_TABLE_INDEXES, WARN_NOT_VISIBLE, WARN_PERMISSION_DENIED, WARN_SKIPPED_NAME, WARN_TRUNCATED,
};
use postgres::PgReadErr;
use raw::{object_list_size, schema_list_size, table_size};
use text::{catalog_text, check_names, schema_allowed};

/// Cache database key for the connection's own database.
/// TODO(FUG-672): key by resolved database name when part 4c adds multi-database introspection.
const OWN_DB_CACHE_KEY: &str = "";

pub(super) fn catalog_error(code: Code, msg: &'static str) -> Error {
    Error::new(code, msg)
}

fn map_pg_err(err: PgCatalogErr) -> Error {
    match err {
        PgCatalogErr::PermissionDenied => catalog_error(Code::PermissionDenied, "permission denied reading database catalog"),
        PgCatalogErr::Timeout => catalog_error(Code::DatabaseTimeout, "reading the database catalog timed out"),
        PgCatalogErr::Unreachable => catalog_error(Code::DatabaseUnreachable, "could not read the database catalog"),
    }
}

fn map_read_err(err: PgReadErr) -> Error {
    match err {
        PgReadErr::NotFound => catalog_error(Code::NotFound, "no such table or view"),
        PgReadErr::Catalog(c) => map_pg_err(c),
    }
}

fn conn_rev(conn: &Connection) -> i64 {
    millis(conn.updated_at)
}

pub(super) struct CatalogCtx {
    pub(super) conn: Connection,
    pub(super) rev: i64,
    pub(super) epoch: CacheEpoch,
    pub(super) lease: Lease,
    pub(super) handle: Arc<PoolHandle>,
}

impl CatalogCtx {
    pub(super) fn key(&self, schema: &str) -> CatalogKey {
        CatalogKey::new(&self.conn.id, OWN_DB_CACHE_KEY, schema)
    }

    pub(super) fn require_schema(&self, effective_db: &str, schema: &str) -> Result<(), Error> {
        if !schema_allowed(&self.conn.settings.schema_filter, effective_db, schema) {
            return Err(catalog_error(Code::NotFound, "the schema is hidden by the connection's schema filter"));
        }
        Ok(())
    }
}

struct BackendKeySlot(Mutex<Option<(i32, i32)>>);

impl BackendKeySlot {
    fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn set(&self, state: &PgSessionState) {
        if state.has_backend_key {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some((state.process_id, state.secret_key));
        }
    }

    fn take(&self) -> Option<(i32, i32)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

pub(super) enum CatalogOp<'s> {
    CurrentDb,
    Schemas,
    Objects(&'s str),
    Table(&'s str, &'s str),
    Ddl(&'s str, &'s str),
    ColumnsBatch(&'s [String]),
}

pub(super) enum CatalogVal {
    CurrentDb(Vec<u8>),
    Schemas(raw::RawSchemaList),
    Objects(raw::RawObjectList),
    Table(Box<raw::RawTableDescription>),
    Ddl(Box<ddl::RawDdl>),
    Columns(completion::RawBatchColumns),
}

impl CatalogOp<'_> {
    async fn run(&self, tx: &mut PgTx<'_>) -> Result<CatalogVal, PgReadErr> {
        match *self {
            Self::CurrentDb => Ok(CatalogVal::CurrentDb(postgres::read_current_database(tx).await?)),
            Self::Schemas => Ok(CatalogVal::Schemas(postgres::read_schemas(tx).await?)),
            Self::Objects(s) => Ok(CatalogVal::Objects(postgres::read_objects(tx, s).await?)),
            Self::Table(s, t) => Ok(CatalogVal::Table(Box::new(postgres::read_table(tx, s, t).await?))),
            Self::Ddl(s, t) => Ok(CatalogVal::Ddl(Box::new(ddl::read_ddl(tx, s, t).await?))),
            Self::ColumnsBatch(schemas) => Ok(CatalogVal::Columns(completion::read_columns_batch(tx, schemas).await?)),
        }
    }
}

/// Runs `op` inside a single `READ ONLY` transaction on a pooled PostgreSQL connection.
/// Retries once on a reused connection that fails as `Unreachable` (I/O or protocol error).
/// Returns a healthy connection to the pool on both `COMMIT` and clean `ROLLBACK` after a
/// server-side refusal (such as `NotFound`).
pub(super) async fn run_pg_tx(handle: &Arc<PoolHandle>, lease: &Lease, op: CatalogOp<'_>) -> Result<CatalogVal, Error> {
    let never = tokio_util::sync::CancellationToken::new();
    run_pg_tx_cancel(handle, lease, op, &never).await
}

/// Like [`run_pg_tx`], also cancelling the server backend via `CancelRequest` when `cancel` fires.
pub(super) async fn run_pg_tx_cancel(
    handle: &Arc<PoolHandle>,
    lease: &Lease,
    op: CatalogOp<'_>,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<CatalogVal, Error> {
    let active_key = Arc::new(BackendKeySlot::new());
    let key_for_cancel = Arc::clone(&active_key);
    let cancel_spec = handle.cancel_spec();
    let lease_cancel = lease.cancelled();

    let work = async {
        let mut attempt = 0;
        loop {
            let mut checked = handle.checkout(attempt > 0).await?;
            let reused = checked.reused();
            let (outcome, idle) = run_once(&mut checked, &active_key, &op).await;
            if idle {
                checked.return_to_pool();
            } else {
                drop(checked);
            }
            match outcome {
                Ok(val) => return Ok(val),
                Err(err) => {
                    let mapped = map_read_err(err);
                    if !idle && reused && attempt == 0 && mapped.code() == Code::DatabaseUnreachable {
                        attempt += 1;
                        continue;
                    }
                    return Err(mapped);
                }
            }
        }
    };

    tokio::select! {
        res = tokio::time::timeout(CATALOG_OUTER_TIMEOUT, work) => match res {
            Ok(inner) => inner,
            Err(_) => {
                cancel_active(&key_for_cancel, &cancel_spec).await;
                Err(catalog_error(Code::DatabaseTimeout, "reading the database catalog timed out"))
            }
        },
        () = lease_cancel => {
            cancel_active(&key_for_cancel, &cancel_spec).await;
            Err(lease.closed_err())
        }
        () = cancel.cancelled() => {
            cancel_active(&key_for_cancel, &cancel_spec).await;
            Err(catalog_error(Code::Canceled, "reading the database catalog was cancelled"))
        }
    }
}

async fn cancel_active(slot: &BackendKeySlot, spec: &crate::pool::DedicatedSpec) {
    if let Some((pid, secret)) = slot.take() {
        let _ = pg::send_cancel_request(spec.ssh.as_deref(), &spec.conn, spec.tls_cfg.clone(), pid, secret).await;
    }
}

async fn run_once(checked: &mut CheckedOut, active_key: &BackendKeySlot, op: &CatalogOp<'_>) -> (Result<CatalogVal, PgReadErr>, bool) {
    let Some(conn) = checked.conn_mut() else {
        return (Err(PgReadErr::Catalog(PgCatalogErr::Unreachable)), false);
    };
    let RawConn::Postgres { stream, state } = &mut conn.raw else {
        return (Err(PgReadErr::Catalog(PgCatalogErr::Unreachable)), false);
    };
    active_key.set(state);
    let mut tx = match PgTx::begin_read_only(stream, state).await {
        Ok(tx) => tx,
        Err(err) => {
            let _ = active_key.take();
            return (Err(PgReadErr::Catalog(err)), false);
        }
    };
    let outcome = op.run(&mut tx).await;
    let idle = match &outcome {
        Ok(_) => tx.commit().await.unwrap_or(false),
        Err(_) if tx.is_healthy() => tx.rollback().await.unwrap_or(false),
        Err(_) => false,
    };
    let _ = active_key.take();
    (outcome, idle)
}

async fn resolve_effective_db(handle: &Arc<PoolHandle>, lease: &Lease, requested: &str) -> Result<String, Error> {
    let saved = &handle.conn().settings.database;
    if !saved.is_empty() {
        if !requested.is_empty() && requested != saved {
            return Err(catalog_unimplemented("introspection of other databases is not yet implemented"));
        }
        return Ok(saved.clone());
    }
    let current = match handle.current_database() {
        Some(name) => name,
        None => {
            let CatalogVal::CurrentDb(bytes) = run_pg_tx(handle, lease, CatalogOp::CurrentDb).await? else {
                return Err(catalog_error(Code::Internal, "unexpected catalog response"));
            };
            let (name, _) = catalog_text(&bytes, MAX_CATALOG_NAME_BYTES);
            if !name.is_empty() {
                handle.set_current_database(name.clone());
            }
            name
        }
    };
    if !requested.is_empty() && requested != current {
        return Err(catalog_unimplemented("introspection of other databases is not yet implemented"));
    }
    Ok(current)
}

impl Database {
    pub(super) async fn catalog_for(self: &Arc<Self>, id: &str, workspace_id: &str, database: &str) -> Result<(CatalogCtx, String), Error> {
        let epoch = self.catalog.epoch(id);
        let conn = self.get(id, workspace_id).await?;
        #[cfg(test)]
        self.catalog.run_after_get();
        if conn.engine != Engine::Postgres {
            return Err(catalog_unimplemented("schema introspection for MySQL is not yet implemented"));
        }
        if !conn.settings.database.is_empty() && !database.is_empty() && database != conn.settings.database {
            return Err(catalog_unimplemented("introspection of other databases is not yet implemented"));
        }
        let lease = self.acquire(id, workspace_id).await?;
        let handle = lease.handle();
        let effective_db = resolve_effective_db(&handle, &lease, database).await?;
        let rev = conn_rev(&conn);
        Ok((CatalogCtx { conn, rev, epoch, lease, handle }, effective_db))
    }

    /// Lists non-system schemas of the connection's own database.
    pub async fn list_schemas(
        self: &Arc<Self>,
        id: &str,
        workspace_id: &str,
        database: &str,
        ignore_filter: bool,
    ) -> Result<SchemaList, Error> {
        let (cc, effective_db) = self.catalog_for(id, workspace_id, database).await?;
        let key = cc.key("");
        if !ignore_filter {
            if let Some(hit) = self.catalog.read(&key, cc.lease.gen(), cc.rev, |e| e.schemas.clone()) {
                return Ok((*hit).clone());
            }
        }
        let CatalogVal::Schemas(raw) = run_pg_tx(&cc.handle, &cc.lease, CatalogOp::Schemas).await? else {
            return Err(catalog_error(Code::Internal, "unexpected catalog response"));
        };
        let list = clean_schemas(raw, &cc.conn, &effective_db, ignore_filter);
        if cc.conn.settings.database.is_empty() && !list.database.is_empty() {
            cc.handle.set_current_database(list.database.clone());
        }
        if !ignore_filter {
            let size = schema_list_size(&list);
            let arc = Arc::new(list.clone());
            self.catalog.store(key, cc.lease.gen(), cc.rev, cc.epoch, size, |entry, _| {
                if entry.schemas.is_some() {
                    return false;
                }
                entry.schemas = Some(arc);
                true
            });
        }
        Ok(list)
    }

    /// Lists tables, views, materialized views, sequences, functions, and procedures of a schema.
    pub async fn list_objects(self: &Arc<Self>, id: &str, workspace_id: &str, database: &str, schema: &str) -> Result<ObjectList, Error> {
        check_names(&[schema])?;
        let (cc, effective_db) = self.catalog_for(id, workspace_id, database).await?;
        cc.require_schema(&effective_db, schema)?;
        let key = cc.key(schema);
        if let Some(hit) = self.catalog.read(&key, cc.lease.gen(), cc.rev, |e| e.objects.clone()) {
            return Ok((*hit).clone());
        }
        let CatalogVal::Objects(raw) = run_pg_tx(&cc.handle, &cc.lease, CatalogOp::Objects(schema)).await? else {
            return Err(catalog_error(Code::Internal, "unexpected catalog response"));
        };
        let list = clean_objects(raw, schema);
        let size = object_list_size(&list);
        let arc = Arc::new(list.clone());
        self.catalog.store(key, cc.lease.gen(), cc.rev, cc.epoch, size, |entry, _| {
            if entry.objects.is_some() {
                return false;
            }
            entry.objects = Some(arc);
            true
        });
        Ok(list)
    }

    /// Describes a table, view, or materialized view in one pooled connection and one transaction.
    pub async fn describe_table(
        self: &Arc<Self>,
        id: &str,
        workspace_id: &str,
        database: &str,
        schema: &str,
        table: &str,
    ) -> Result<TableDescription, Error> {
        check_names(&[schema, table])?;
        let (cc, effective_db) = self.catalog_for(id, workspace_id, database).await?;
        cc.require_schema(&effective_db, schema)?;
        let key = cc.key(schema);
        if let Some(hit) = self.catalog.read(&key, cc.lease.gen(), cc.rev, |e| e.tables.get(table).cloned()) {
            return Ok((*hit).clone());
        }
        let CatalogVal::Table(raw) = run_pg_tx(&cc.handle, &cc.lease, CatalogOp::Table(schema, table)).await? else {
            return Err(catalog_error(Code::Internal, "unexpected catalog response"));
        };
        let desc = clean_table(*raw, &cc.conn);
        let size = table_size(&desc);
        let stamp = StoreStamp { gen: cc.lease.gen(), rev: cc.rev, epoch: cc.epoch };
        self.catalog.store_table(key, stamp, table, size, Arc::new(desc.clone()));
        Ok(desc)
    }

    /// Drops cached introspection entries for one schema, or for the whole database when empty.
    pub async fn refresh_schema(self: &Arc<Self>, id: &str, workspace_id: &str, database: &str, schema: &str) -> Result<(), Error> {
        if !schema.is_empty() {
            check_names(&[schema])?;
        }
        let conn = self.get(id, workspace_id).await?;
        if conn.engine != Engine::Postgres {
            return Err(catalog_unimplemented("schema introspection for MySQL is not yet implemented"));
        }
        if !conn.settings.database.is_empty() {
            if !database.is_empty() && database != conn.settings.database {
                return Err(catalog_unimplemented("introspection of other databases is not yet implemented"));
            }
        } else if !database.is_empty() {
            let lease = self.acquire(id, workspace_id).await?;
            let handle = lease.handle();
            let _ = resolve_effective_db(&handle, &lease, database).await?;
        }
        self.catalog.invalidate(id, OWN_DB_CACHE_KEY, schema, schema.is_empty());
        Ok(())
    }

    /// Drops the entire catalog cache for `id` (called after DDL and when a DDL transaction ends).
    pub(crate) fn invalidate_catalog(&self, id: &str) {
        self.catalog.invalidate(id, "", "", true);
    }
}

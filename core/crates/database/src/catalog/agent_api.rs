//! Cancellable catalog read entry points for the agent schema tool (DBA-16).
//!
//! Sharing `run_pg_tx_cancel` ensures cancelling an agent schema read sends a PostgreSQL
//! `CancelRequest` so the server does not stay blocked until its own statement timeout.

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use tokio_util::sync::CancellationToken;

use super::cache::StoreStamp;
use super::clean::{clean_objects, clean_schemas, clean_table};
use super::ddl::Ddl;
use super::ddl_build::build_ddl;
use super::model::{ObjectList, SchemaList, TableDescription};
use super::raw::{object_list_size, schema_list_size, table_size};
use super::text::check_names;
use super::{catalog_error, run_pg_tx_cancel, CatalogOp, CatalogVal};
use crate::service::Database;

impl Database {
    pub(crate) async fn list_schemas_cancellable(
        self: &Arc<Self>,
        id: &str,
        workspace_id: &str,
        cancel: &CancellationToken,
    ) -> Result<SchemaList, Error> {
        let (cc, effective_db) = self.catalog_for(id, workspace_id, "").await?;
        let key = cc.key("");
        if let Some(hit) = self.catalog.read(&key, cc.lease.gen(), cc.rev, |e| e.schemas.clone()) {
            return Ok((*hit).clone());
        }
        let CatalogVal::Schemas(raw) = run_pg_tx_cancel(&cc.handle, &cc.lease, CatalogOp::Schemas, cancel).await? else {
            return Err(catalog_error(Code::Internal, "unexpected catalog response"));
        };
        let list = clean_schemas(raw, &cc.conn, &effective_db, false);
        if cc.conn.settings.database.is_empty() && !list.database.is_empty() {
            cc.handle.set_current_database(list.database.clone());
        }
        let size = schema_list_size(&list);
        let arc = Arc::new(list.clone());
        self.catalog.store(key, cc.lease.gen(), cc.rev, cc.epoch, size, |entry, _| {
            if entry.schemas.is_some() {
                return false;
            }
            entry.schemas = Some(arc);
            true
        });
        Ok(list)
    }

    pub(crate) async fn list_objects_cancellable(
        self: &Arc<Self>,
        id: &str,
        workspace_id: &str,
        schema: &str,
        cancel: &CancellationToken,
    ) -> Result<ObjectList, Error> {
        check_names(&[schema])?;
        let (cc, effective_db) = self.catalog_for(id, workspace_id, "").await?;
        cc.require_schema(&effective_db, schema)?;
        let key = cc.key(schema);
        if let Some(hit) = self.catalog.read(&key, cc.lease.gen(), cc.rev, |e| e.objects.clone()) {
            return Ok((*hit).clone());
        }
        let CatalogVal::Objects(raw) = run_pg_tx_cancel(&cc.handle, &cc.lease, CatalogOp::Objects(schema), cancel).await? else {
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

    pub(crate) async fn describe_table_cancellable(
        self: &Arc<Self>,
        id: &str,
        workspace_id: &str,
        schema: &str,
        table: &str,
        cancel: &CancellationToken,
    ) -> Result<TableDescription, Error> {
        check_names(&[schema, table])?;
        let (cc, effective_db) = self.catalog_for(id, workspace_id, "").await?;
        cc.require_schema(&effective_db, schema)?;
        let key = cc.key(schema);
        if let Some(hit) = self.catalog.read(&key, cc.lease.gen(), cc.rev, |e| e.tables.get(table).cloned()) {
            return Ok((*hit).clone());
        }
        let CatalogVal::Table(raw) = run_pg_tx_cancel(&cc.handle, &cc.lease, CatalogOp::Table(schema, table), cancel).await? else {
            return Err(catalog_error(Code::Internal, "unexpected catalog response"));
        };
        let desc = clean_table(*raw, &cc.conn);
        let size = table_size(&desc);
        let stamp = StoreStamp { gen: cc.lease.gen(), rev: cc.rev, epoch: cc.epoch };
        self.catalog.store_table(key, stamp, table, size, Arc::new(desc.clone()));
        Ok(desc)
    }

    pub(crate) async fn table_ddl_cancellable(
        self: &Arc<Self>,
        id: &str,
        workspace_id: &str,
        schema: &str,
        table: &str,
        cancel: &CancellationToken,
    ) -> Result<Ddl, Error> {
        check_names(&[schema, table])?;
        let (cc, effective_db) = self.catalog_for(id, workspace_id, "").await?;
        cc.require_schema(&effective_db, schema)?;
        let CatalogVal::Ddl(raw) = run_pg_tx_cancel(&cc.handle, &cc.lease, CatalogOp::Ddl(schema, table), cancel).await? else {
            return Err(catalog_error(Code::Internal, "unexpected catalog response"));
        };
        Ok(build_ddl(*raw))
    }
}

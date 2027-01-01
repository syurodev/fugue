//! RPC handlers and protobuf conversions for PostgreSQL schema introspection:
//! `ListSchemas`, `ListObjects`, `DescribeTable`, and `RefreshSchema`.

use std::sync::Arc;

use fugue_database::{
    is_catalog_unimplemented, Column, CompletionSchema, Database, FkDirection, ForeignKey, Ident, Index, Key, Object, ObjectKind,
    TableDescription, Warning,
};
use fugue_platform::errcode::Error;
use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_rpc::{ErrorCode, RpcError, RpcResult};

use super::refused;

fn map_err(action: &'static str) -> impl Fn(Error) -> RpcError {
    move |err| {
        if is_catalog_unimplemented(&err) {
            RpcError::new(ErrorCode::Unimplemented, err.message())
        } else {
            refused(action)(err)
        }
    }
}

fn db_ident(id: Ident) -> pb::DbIdent {
    pb::DbIdent { name: id.name, display: id.display, ..Default::default() }
}

fn db_warning(w: Warning) -> pb::DbCatalogWarning {
    pb::DbCatalogWarning { code: w.code, schema: w.schema, object: w.object, ..Default::default() }
}

fn object_kind(kind: ObjectKind) -> pb::DbObjectKind {
    match kind {
        ObjectKind::Table => pb::DbObjectKind::DB_OBJECT_KIND_TABLE,
        ObjectKind::View => pb::DbObjectKind::DB_OBJECT_KIND_VIEW,
        ObjectKind::MaterializedView => pb::DbObjectKind::DB_OBJECT_KIND_MATERIALIZED_VIEW,
        ObjectKind::Sequence => pb::DbObjectKind::DB_OBJECT_KIND_SEQUENCE,
        ObjectKind::Function => pb::DbObjectKind::DB_OBJECT_KIND_FUNCTION,
        ObjectKind::Procedure => pb::DbObjectKind::DB_OBJECT_KIND_PROCEDURE,
    }
}

fn db_object(o: Object) -> pb::DbObject {
    pb::DbObject { name: Some(db_ident(o.name)).into(), kind: object_kind(o.kind).into(), ..Default::default() }
}

fn db_column(c: Column) -> pb::DbColumn {
    pb::DbColumn {
        name: Some(db_ident(c.name)).into(),
        ordinal: c.ordinal,
        r#type: c.col_type,
        nullable: c.nullable,
        default_expression: c.default_expression,
        has_default: c.has_default,
        generated: c.generated,
        comment: c.comment,
        sensitive: c.sensitive,
        ..Default::default()
    }
}

fn db_key(k: Key) -> pb::DbKey {
    pb::DbKey { name: k.name, columns: k.columns.into_iter().map(db_ident).collect(), ..Default::default() }
}

fn db_index(ix: Index) -> pb::DbIndex {
    pb::DbIndex {
        name: ix.name,
        method: ix.method,
        unique: ix.unique,
        primary: ix.primary,
        constraint: ix.constraint,
        columns: ix.columns,
        definition: ix.definition,
        ..Default::default()
    }
}

fn db_fk(fk: ForeignKey) -> pb::DbForeignKey {
    pb::DbForeignKey {
        name: fk.name,
        outgoing: fk.direction == FkDirection::Outgoing,
        schema: Some(db_ident(fk.schema)).into(),
        table: Some(db_ident(fk.table)).into(),
        columns: fk.columns.into_iter().map(db_ident).collect(),
        ref_schema: Some(db_ident(fk.ref_schema)).into(),
        ref_table: Some(db_ident(fk.ref_table)).into(),
        ref_columns: fk.ref_columns.into_iter().map(db_ident).collect(),
        on_update: fk.on_update,
        on_delete: fk.on_delete,
        ..Default::default()
    }
}

fn describe_response(d: TableDescription) -> pb::DescribeTableResponse {
    pb::DescribeTableResponse {
        schema: Some(db_ident(d.schema)).into(),
        name: Some(db_ident(d.name)).into(),
        kind: object_kind(d.kind).into(),
        comment: d.comment,
        columns: d.columns.into_iter().map(db_column).collect(),
        primary_key: d.primary_key.map(db_key).into(),
        unique_keys: d.unique_keys.into_iter().map(db_key).collect(),
        indexes: d.indexes.into_iter().map(db_index).collect(),
        foreign_keys: d.foreign_keys.into_iter().map(db_fk).collect(),
        referenced_by: d.referenced_by.into_iter().map(db_fk).collect(),
        estimated_rows: d.estimated_rows,
        warnings: d.warnings.into_iter().map(db_warning).collect(),
        ..Default::default()
    }
}

pub(super) async fn list_schemas(db: Arc<Database>, req: pb::ListSchemasRequest) -> RpcResult<pb::ListSchemasResponse> {
    let list = db.list_schemas(&req.id, &req.workspace_id, &req.database, req.ignore_filter).await.map_err(map_err("list schemas"))?;
    let schemas = list
        .schemas
        .into_iter()
        .map(|s| pb::DbSchema { name: Some(db_ident(s.name)).into(), comment: s.comment, accessible: s.accessible, ..Default::default() })
        .collect();
    let warnings = list.warnings.into_iter().map(db_warning).collect();
    Ok(pb::ListSchemasResponse { schemas, warnings, database_name: list.database, ..Default::default() })
}

pub(super) async fn list_objects(db: Arc<Database>, req: pb::ListObjectsRequest) -> RpcResult<pb::ListObjectsResponse> {
    let list = db.list_objects(&req.id, &req.workspace_id, &req.database, &req.schema).await.map_err(map_err("list objects"))?;
    let objects = list.objects.into_iter().map(db_object).collect();
    let warnings = list.warnings.into_iter().map(db_warning).collect();
    Ok(pb::ListObjectsResponse { objects, warnings, ..Default::default() })
}

pub(super) async fn describe_table(db: Arc<Database>, req: pb::DescribeTableRequest) -> RpcResult<pb::DescribeTableResponse> {
    let desc =
        db.describe_table(&req.id, &req.workspace_id, &req.database, &req.schema, &req.table).await.map_err(map_err("describe table"))?;
    Ok(describe_response(desc))
}

pub(super) async fn refresh_schema(db: Arc<Database>, req: pb::RefreshSchemaRequest) -> RpcResult<pb::RefreshSchemaResponse> {
    db.refresh_schema(&req.id, &req.workspace_id, &req.database, &req.schema).await.map_err(map_err("refresh schema"))?;
    Ok(pb::RefreshSchemaResponse::default())
}

fn db_completion_schema(s: CompletionSchema) -> pb::DbCompletionSchema {
    pb::DbCompletionSchema {
        name: Some(db_ident(s.name)).into(),
        tables: s
            .tables
            .into_iter()
            .map(|t| pb::DbCompletionTable {
                name: Some(db_ident(t.name)).into(),
                kind: object_kind(t.kind).into(),
                columns: t
                    .columns
                    .into_iter()
                    .map(|c| pb::DbCompletionColumn { name: Some(db_ident(c.name)).into(), r#type: c.col_type, ..Default::default() })
                    .collect(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

pub(super) async fn table_ddl(db: Arc<Database>, req: pb::TableDdlRequest) -> RpcResult<pb::TableDdlResponse> {
    let ddl = db.table_ddl(&req.id, &req.workspace_id, &req.database, &req.schema, &req.table).await.map_err(map_err("read table ddl"))?;
    Ok(pb::TableDdlResponse {
        ddl: ddl.text,
        has_hidden_characters: ddl.has_hidden_characters,
        warnings: ddl.warnings.into_iter().map(db_warning).collect(),
        ..Default::default()
    })
}

pub(super) async fn completion_snapshot(
    db: Arc<Database>,
    req: pb::CompletionSnapshotRequest,
) -> RpcResult<pb::CompletionSnapshotResponse> {
    let snap = db
        .completion_snapshot(&req.id, &req.workspace_id, &req.database, &req.schemas)
        .await
        .map_err(map_err("read completion snapshot"))?;
    Ok(pb::CompletionSnapshotResponse {
        schemas: snap.schemas.into_iter().map(db_completion_schema).collect(),
        truncated: snap.truncated,
        warnings: snap.warnings.into_iter().map(db_warning).collect(),
        ..Default::default()
    })
}

//! Raw server-byte types and cache size estimators for schema introspection.

use super::model::{FkDirection, ForeignKey, Ident, Index, Key, ObjectKind, ObjectList, SchemaList, TableDescription, Warning};

const ITEM_OVERHEAD: usize = 64;

pub(crate) struct RawSchema {
    pub(crate) name: Vec<u8>,
    pub(crate) comment: Vec<u8>,
    pub(crate) accessible: bool,
}

pub(crate) struct RawSchemaList {
    pub(crate) schemas: Vec<RawSchema>,
    pub(crate) warnings: Vec<Warning>,
    pub(crate) database: Vec<u8>,
}

pub(crate) struct RawObject {
    pub(crate) name: Vec<u8>,
    pub(crate) kind: ObjectKind,
}

pub(crate) struct RawObjectList {
    pub(crate) objects: Vec<RawObject>,
    pub(crate) warnings: Vec<Warning>,
}

pub(crate) struct RawColumn {
    pub(crate) name: Vec<u8>,
    pub(crate) ordinal: u32,
    pub(crate) col_type: Vec<u8>,
    pub(crate) nullable: bool,
    pub(crate) default_expression: Vec<u8>,
    pub(crate) has_default: bool,
    pub(crate) generated: String,
    pub(crate) comment: Vec<u8>,
}

pub(crate) struct RawKey {
    pub(crate) name: Vec<u8>,
    pub(crate) columns: Vec<Vec<u8>>,
}

pub(crate) struct RawIndex {
    pub(crate) name: Vec<u8>,
    pub(crate) method: Vec<u8>,
    pub(crate) unique: bool,
    pub(crate) primary: bool,
    pub(crate) constraint: bool,
    pub(crate) columns: Vec<Vec<u8>>,
    pub(crate) definition: Vec<u8>,
}

pub(crate) struct RawForeignKey {
    pub(crate) name: Vec<u8>,
    pub(crate) direction: FkDirection,
    pub(crate) schema: Vec<u8>,
    pub(crate) table: Vec<u8>,
    pub(crate) columns: Vec<Vec<u8>>,
    pub(crate) ref_schema: Vec<u8>,
    pub(crate) ref_table: Vec<u8>,
    pub(crate) ref_columns: Vec<Vec<u8>>,
    pub(crate) on_update: Vec<u8>,
    pub(crate) on_delete: Vec<u8>,
}

pub(crate) struct RawTableDescription {
    pub(crate) schema: Vec<u8>,
    pub(crate) name: Vec<u8>,
    pub(crate) kind: ObjectKind,
    pub(crate) comment: Vec<u8>,
    pub(crate) columns: Vec<RawColumn>,
    pub(crate) primary_key: Option<RawKey>,
    pub(crate) unique_keys: Vec<RawKey>,
    pub(crate) indexes: Vec<RawIndex>,
    pub(crate) foreign_keys: Vec<RawForeignKey>,
    pub(crate) foreign_keys_truncated: bool,
    pub(crate) referenced_by: Vec<RawForeignKey>,
    pub(crate) referenced_by_truncated: bool,
    pub(crate) estimated_rows: i64,
    pub(crate) warnings: Vec<Warning>,
}

pub(crate) fn ident_size(id: &Ident) -> usize {
    id.name.len() + id.display.len()
}

pub(crate) fn warning_size(w: &Warning) -> usize {
    w.code.len() + w.schema.len() + w.object.len() + ITEM_OVERHEAD
}

pub(crate) fn warnings_size(ws: &[Warning]) -> usize {
    ws.iter().map(warning_size).sum()
}

pub(crate) fn schema_list_size(l: &SchemaList) -> usize {
    let items: usize = l.schemas.iter().map(|s| ident_size(&s.name) + s.comment.len() + ITEM_OVERHEAD).sum();
    items + warnings_size(&l.warnings) + l.database.len()
}

pub(crate) fn object_list_size(l: &ObjectList) -> usize {
    let items: usize = l.objects.iter().map(|o| ident_size(&o.name) + ITEM_OVERHEAD).sum();
    items + ident_size(&l.schema) + warnings_size(&l.warnings)
}

fn idents_size(ids: &[Ident]) -> usize {
    ids.iter().map(|i| ident_size(i) + ITEM_OVERHEAD).sum()
}

fn key_size(k: &Key) -> usize {
    k.name.len() + idents_size(&k.columns) + ITEM_OVERHEAD
}

fn index_size(ix: &Index) -> usize {
    let cols: usize = ix.columns.iter().map(|c| c.len() + ITEM_OVERHEAD).sum();
    ix.name.len() + ix.method.len() + ix.definition.len() + cols + ITEM_OVERHEAD
}

fn fk_size(fk: &ForeignKey) -> usize {
    fk.name.len()
        + ident_size(&fk.schema)
        + ident_size(&fk.table)
        + ident_size(&fk.ref_schema)
        + ident_size(&fk.ref_table)
        + idents_size(&fk.columns)
        + idents_size(&fk.ref_columns)
        + fk.on_update.len()
        + fk.on_delete.len()
        + ITEM_OVERHEAD
}

pub(crate) fn table_size(d: &TableDescription) -> usize {
    let cols: usize = d
        .columns
        .iter()
        .map(|c| ident_size(&c.name) + c.col_type.len() + c.default_expression.len() + c.comment.len() + ITEM_OVERHEAD)
        .sum();
    let pk = d.primary_key.as_ref().map_or(0, key_size);
    let uqs: usize = d.unique_keys.iter().map(key_size).sum();
    let ixs: usize = d.indexes.iter().map(index_size).sum();
    let fks: usize = d.foreign_keys.iter().chain(d.referenced_by.iter()).map(fk_size).sum();
    ident_size(&d.schema) + ident_size(&d.name) + d.comment.len() + warnings_size(&d.warnings) + cols + pk + uqs + ixs + fks
}

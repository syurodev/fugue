//! Table schema metadata types from `DescribeTable` (FUG-531).

use super::database_catalog::{DbIdent, DbObjectKind, DbWarning};
use super::pb::database as pb;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DbColumn {
    pub name: DbIdent,
    pub ordinal: u32,
    pub col_type: String,
    pub nullable: bool,
    pub default_expression: String,
    pub has_default: bool,
    pub generated: String,
    pub comment: String,
    pub sensitive: bool,
}

impl From<pb::DbColumn> for DbColumn {
    fn from(c: pb::DbColumn) -> Self {
        Self {
            name: c.name.unwrap_or_default().into(),
            ordinal: c.ordinal,
            col_type: c.r#type,
            nullable: c.nullable,
            default_expression: c.default_expression,
            has_default: c.has_default,
            generated: c.generated,
            comment: c.comment,
            sensitive: c.sensitive,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DbKey {
    pub name: String,
    pub columns: Vec<DbIdent>,
}

impl From<pb::DbKey> for DbKey {
    fn from(k: pb::DbKey) -> Self {
        Self { name: k.name, columns: k.columns.into_iter().map(Into::into).collect() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DbIndex {
    pub name: String,
    pub method: String,
    pub unique: bool,
    pub primary: bool,
    pub constraint: bool,
    pub columns: Vec<String>,
    pub definition: String,
}

impl From<pb::DbIndex> for DbIndex {
    fn from(i: pb::DbIndex) -> Self {
        Self {
            name: i.name,
            method: i.method,
            unique: i.unique,
            primary: i.primary,
            constraint: i.constraint,
            columns: i.columns,
            definition: i.definition,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DbForeignKey {
    pub name: String,
    pub outgoing: bool,
    pub schema: DbIdent,
    pub table: DbIdent,
    pub columns: Vec<DbIdent>,
    pub ref_schema: DbIdent,
    pub ref_table: DbIdent,
    pub ref_columns: Vec<DbIdent>,
    pub on_update: String,
    pub on_delete: String,
}

impl From<pb::DbForeignKey> for DbForeignKey {
    fn from(fk: pb::DbForeignKey) -> Self {
        Self {
            name: fk.name,
            outgoing: fk.outgoing,
            schema: fk.schema.unwrap_or_default().into(),
            table: fk.table.unwrap_or_default().into(),
            columns: fk.columns.into_iter().map(Into::into).collect(),
            ref_schema: fk.ref_schema.unwrap_or_default().into(),
            ref_table: fk.ref_table.unwrap_or_default().into(),
            ref_columns: fk.ref_columns.into_iter().map(Into::into).collect(),
            on_update: fk.on_update,
            on_delete: fk.on_delete,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DbTableDescription {
    pub schema: DbIdent,
    pub name: DbIdent,
    pub kind: DbObjectKind,
    pub comment: String,
    pub columns: Vec<DbColumn>,
    pub primary_key: Option<DbKey>,
    pub unique_keys: Vec<DbKey>,
    pub indexes: Vec<DbIndex>,
    pub foreign_keys: Vec<DbForeignKey>,
    pub referenced_by: Vec<DbForeignKey>,
    /// Server estimate, or -1 when unknown.
    pub estimated_rows: i64,
    pub warnings: Vec<DbWarning>,
}

impl From<pb::DescribeTableResponse> for DbTableDescription {
    fn from(r: pb::DescribeTableResponse) -> Self {
        let kind = match pb::DbObjectKind::try_from(r.kind) {
            Ok(pb::DbObjectKind::Table) => DbObjectKind::Table,
            Ok(pb::DbObjectKind::View) => DbObjectKind::View,
            Ok(pb::DbObjectKind::MaterializedView) => DbObjectKind::MaterializedView,
            Ok(pb::DbObjectKind::Sequence) => DbObjectKind::Sequence,
            Ok(pb::DbObjectKind::Function) => DbObjectKind::Function,
            Ok(pb::DbObjectKind::Procedure) => DbObjectKind::Procedure,
            _ => DbObjectKind::Unknown,
        };
        Self {
            schema: r.schema.unwrap_or_default().into(),
            name: r.name.unwrap_or_default().into(),
            kind,
            comment: r.comment,
            columns: r.columns.into_iter().map(Into::into).collect(),
            primary_key: r.primary_key.map(Into::into),
            unique_keys: r.unique_keys.into_iter().map(Into::into).collect(),
            indexes: r.indexes.into_iter().map(Into::into).collect(),
            foreign_keys: r.foreign_keys.into_iter().map(Into::into).collect(),
            referenced_by: r.referenced_by.into_iter().map(Into::into).collect(),
            estimated_rows: r.estimated_rows,
            warnings: r.warnings.into_iter().map(Into::into).collect(),
        }
    }
}

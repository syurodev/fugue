//! Cleaning, routine deduplication, and count/byte cap enforcement for raw catalog reads.

use std::collections::HashSet;

use super::model::{
    Column, FkDirection, ForeignKey, Ident, Index, Key, Object, ObjectKind, ObjectList, SchemaInfo, SchemaList, TableDescription, Warning,
    MAX_CATALOG_COMMENT_BYTES, MAX_CATALOG_NAME_BYTES, MAX_CATALOG_RESPONSE_BYTES, MAX_KEY_COLUMNS, MAX_OBJECTS, MAX_SCHEMAS,
    MAX_TABLE_COLUMNS, MAX_TABLE_INDEXES, RESPONSE_WARNING_HEADROOM, WARN_PERMISSION_DENIED, WARN_SKIPPED_NAME, WARN_TRUNCATED,
};
use super::raw::{RawForeignKey, RawIndex, RawKey, RawObjectList, RawSchemaList, RawTableDescription};
use super::text::{catalog_ident, catalog_text, column_sensitive, display_name, repair_ident, schema_allowed};
use crate::model::{Connection, Engine};

/// Maximum usable payload bytes before reserving headroom for warning entries.
const MAX_PAYLOAD_BYTES: usize = MAX_CATALOG_RESPONSE_BYTES - RESPONSE_WARNING_HEADROOM;

fn clean_warnings(raw: Vec<Warning>) -> Vec<Warning> {
    raw.into_iter().map(|w| Warning { code: w.code, schema: display_name(&w.schema), object: display_name(&w.object) }).collect()
}

fn wire_ident(id: &Ident) -> usize {
    id.name.len() + id.display.len() + 8
}

fn wire_warning(w: &Warning) -> usize {
    w.code.len() + w.schema.len() + w.object.len() + 12
}

struct Budget {
    used: usize,
}

impl Budget {
    fn new(initial: usize) -> Self {
        Self { used: initial }
    }

    fn take(&mut self, bytes: usize) -> bool {
        if self.used.saturating_add(bytes) > MAX_PAYLOAD_BYTES {
            return false;
        }
        self.used += bytes;
        true
    }
}

/// Cleans raw schema rows, applies the schema filter, reports inaccessible schemas, and enforces
/// both [`MAX_SCHEMAS`] and [`MAX_CATALOG_RESPONSE_BYTES`].
pub(crate) fn clean_schemas(raw: RawSchemaList, conn: &Connection, db: &str, ignore_filter: bool) -> SchemaList {
    let mut warnings = clean_warnings(raw.warnings);
    let (database, _) = catalog_text(&raw.database, MAX_CATALOG_NAME_BYTES);
    let mut truncated = raw.schemas.len() > MAX_SCHEMAS;
    let filter: &[String] = if ignore_filter { &[] } else { &conn.settings.schema_filter };
    let mut budget = Budget::new(database.len() + warnings.iter().map(wire_warning).sum::<usize>());
    let mut schemas = Vec::with_capacity(raw.schemas.len().min(MAX_SCHEMAS));

    for item in raw.schemas {
        let Some(name) = catalog_ident(&item.name) else {
            warnings.push(Warning { code: WARN_SKIPPED_NAME.to_owned(), ..Warning::default() });
            continue;
        };
        if !schema_allowed(filter, db, &name.name) {
            continue;
        }
        if schemas.len() >= MAX_SCHEMAS {
            truncated = true;
            break;
        }
        let (comment, comment_truncated) = catalog_text(&item.comment, MAX_CATALOG_COMMENT_BYTES);
        let entry_bytes = wire_ident(&name) + comment.len() + 16;
        if !budget.take(entry_bytes) {
            truncated = true;
            break;
        }
        if !item.accessible {
            warnings.push(Warning { code: WARN_PERMISSION_DENIED.to_owned(), schema: name.display.clone(), object: String::new() });
        }
        schemas.push(SchemaInfo { name, comment, accessible: item.accessible, comment_truncated });
    }
    if truncated {
        warnings.push(Warning { code: WARN_TRUNCATED.to_owned(), ..Warning::default() });
    }
    SchemaList { schemas, warnings, database }
}

/// Cleans raw objects of one schema, deduplicates overloaded routines by `(name, kind)`, and
/// enforces both [`MAX_OBJECTS`] and [`MAX_CATALOG_RESPONSE_BYTES`].
pub(crate) fn clean_objects(raw: RawObjectList, schema: &str) -> ObjectList {
    let schema_id = repair_ident(schema.as_bytes());
    let mut warnings = clean_warnings(raw.warnings);
    let mut budget = Budget::new(warnings.iter().map(wire_warning).sum::<usize>());
    let mut objects = Vec::with_capacity(raw.objects.len().min(MAX_OBJECTS));
    let mut seen_routines: HashSet<(String, ObjectKind)> = HashSet::new();
    let mut truncated = false;

    for item in raw.objects {
        let Some(name) = catalog_ident(&item.name) else {
            warnings.push(Warning { code: WARN_SKIPPED_NAME.to_owned(), schema: schema_id.display.clone(), object: String::new() });
            continue;
        };
        if matches!(item.kind, ObjectKind::Function | ObjectKind::Procedure) && !seen_routines.insert((name.name.clone(), item.kind)) {
            continue;
        }
        if objects.len() >= MAX_OBJECTS {
            truncated = true;
            break;
        }
        let entry_bytes = wire_ident(&name) + 12;
        if !budget.take(entry_bytes) {
            truncated = true;
            break;
        }
        objects.push(Object { name, kind: item.kind });
    }
    if truncated {
        warnings.push(Warning { code: WARN_TRUNCATED.to_owned(), schema: schema_id.display.clone(), object: String::new() });
    }
    ObjectList { schema: schema_id, objects, warnings }
}

fn clean_key(raw: RawKey, cut: &mut bool, budget: &mut Budget) -> Option<Key> {
    let (name, name_cut) = catalog_text(&raw.name, MAX_CATALOG_NAME_BYTES);
    *cut |= name_cut;
    if raw.columns.len() > MAX_KEY_COLUMNS {
        *cut = true;
    }
    let columns: Vec<Ident> = raw.columns.into_iter().take(MAX_KEY_COLUMNS).map(|c| repair_ident(&c)).collect();
    let bytes = name.len() + columns.iter().map(wire_ident).sum::<usize>() + 16;
    if !budget.take(bytes) {
        *cut = true;
        return None;
    }
    Some(Key { name, columns })
}

fn clean_index(raw: RawIndex, cut: &mut bool, budget: &mut Budget) -> Option<Index> {
    let (name, n_cut) = catalog_text(&raw.name, MAX_CATALOG_NAME_BYTES);
    let (method, m_cut) = catalog_text(&raw.method, MAX_CATALOG_NAME_BYTES);
    let (definition, definition_truncated) = catalog_text(&raw.definition, MAX_CATALOG_COMMENT_BYTES);
    *cut |= n_cut || m_cut || definition_truncated;
    if raw.columns.len() > MAX_KEY_COLUMNS {
        *cut = true;
    }
    let mut columns = Vec::with_capacity(raw.columns.len().min(MAX_KEY_COLUMNS));
    let mut columns_truncated = Vec::with_capacity(raw.columns.len().min(MAX_KEY_COLUMNS));
    for c in raw.columns.into_iter().take(MAX_KEY_COLUMNS) {
        let (s, c_cut) = catalog_text(&c, MAX_CATALOG_COMMENT_BYTES);
        *cut |= c_cut;
        columns.push(s);
        columns_truncated.push(c_cut);
    }
    let bytes = name.len() + method.len() + definition.len() + columns.iter().map(|c| c.len() + 4).sum::<usize>() + 24;
    if !budget.take(bytes) {
        *cut = true;
        return None;
    }
    Some(Index {
        name,
        method,
        unique: raw.unique,
        primary: raw.primary,
        constraint: raw.constraint,
        columns,
        definition,
        columns_truncated,
        definition_truncated,
    })
}

fn clean_fk(raw: RawForeignKey, cut: &mut bool, budget: &mut Budget) -> Option<ForeignKey> {
    let (name, n_cut) = catalog_text(&raw.name, MAX_CATALOG_NAME_BYTES);
    let (on_update, _) = catalog_text(&raw.on_update, 32);
    let (on_delete, _) = catalog_text(&raw.on_delete, 32);
    *cut |= n_cut;
    if raw.columns.len() > MAX_KEY_COLUMNS || raw.ref_columns.len() > MAX_KEY_COLUMNS {
        *cut = true;
    }
    let schema = repair_ident(&raw.schema);
    let table = repair_ident(&raw.table);
    let ref_schema = repair_ident(&raw.ref_schema);
    let ref_table = repair_ident(&raw.ref_table);
    let columns: Vec<Ident> = raw.columns.into_iter().take(MAX_KEY_COLUMNS).map(|c| repair_ident(&c)).collect();
    let ref_columns: Vec<Ident> = raw.ref_columns.into_iter().take(MAX_KEY_COLUMNS).map(|c| repair_ident(&c)).collect();
    let bytes = name.len()
        + on_update.len()
        + on_delete.len()
        + wire_ident(&schema)
        + wire_ident(&table)
        + wire_ident(&ref_schema)
        + wire_ident(&ref_table)
        + columns.iter().map(wire_ident).sum::<usize>()
        + ref_columns.iter().map(wire_ident).sum::<usize>()
        + 32;
    if !budget.take(bytes) {
        *cut = true;
        return None;
    }
    Some(ForeignKey { name, direction: raw.direction, schema, table, columns, ref_schema, ref_table, ref_columns, on_update, on_delete })
}

/// Cleans a raw table description, marks sensitive columns, and enforces all count and byte caps.
pub(crate) fn clean_table(raw: RawTableDescription, conn: &Connection) -> TableDescription {
    let schema = repair_ident(&raw.schema);
    let name = repair_ident(&raw.name);
    let mut warnings = clean_warnings(raw.warnings);
    let mut cut = false;
    let (comment, comment_truncated) = catalog_text(&raw.comment, MAX_CATALOG_COMMENT_BYTES);
    cut |= comment_truncated;
    let mut budget =
        Budget::new(wire_ident(&schema) + wire_ident(&name) + comment.len() + warnings.iter().map(wire_warning).sum::<usize>());
    let fold = conn.engine == Engine::MySql;

    let mut columns = Vec::with_capacity(raw.columns.len().min(MAX_TABLE_COLUMNS));
    if raw.columns.len() > MAX_TABLE_COLUMNS {
        cut = true;
    }
    for col in raw.columns.into_iter().take(MAX_TABLE_COLUMNS) {
        let Some(col_name) = catalog_ident(&col.name) else {
            warnings.push(Warning { code: WARN_SKIPPED_NAME.to_owned(), schema: schema.display.clone(), object: name.display.clone() });
            continue;
        };
        let (col_type, t_cut) = catalog_text(&col.col_type, MAX_CATALOG_COMMENT_BYTES);
        let (default_expression, default_truncated) = catalog_text(&col.default_expression, MAX_CATALOG_COMMENT_BYTES);
        let (col_comment, comment_truncated) = catalog_text(&col.comment, MAX_CATALOG_COMMENT_BYTES);
        cut |= t_cut || default_truncated || comment_truncated;
        let bytes = wire_ident(&col_name) + col_type.len() + default_expression.len() + col_comment.len() + col.generated.len() + 24;
        if !budget.take(bytes) {
            cut = true;
            break;
        }
        let sensitive = column_sensitive(&conn.settings.sensitive_columns, fold, &schema.name, &name.name, &col_name.name);
        columns.push(Column {
            name: col_name,
            ordinal: col.ordinal,
            col_type,
            nullable: col.nullable,
            default_expression,
            has_default: col.has_default,
            generated: col.generated,
            comment: col_comment,
            sensitive,
            default_truncated,
            comment_truncated,
        });
    }

    let primary_key = raw.primary_key.and_then(|k| clean_key(k, &mut cut, &mut budget));
    cut |= raw.unique_keys.len() > MAX_TABLE_INDEXES;
    let unique_keys = raw.unique_keys.into_iter().take(MAX_TABLE_INDEXES).filter_map(|k| clean_key(k, &mut cut, &mut budget)).collect();
    cut |= raw.indexes.len() > MAX_TABLE_INDEXES;
    let indexes = raw.indexes.into_iter().take(MAX_TABLE_INDEXES).filter_map(|ix| clean_index(ix, &mut cut, &mut budget)).collect();
    cut |= raw.foreign_keys.len() > MAX_TABLE_INDEXES
        || raw.foreign_keys_truncated
        || raw.referenced_by.len() > MAX_TABLE_INDEXES
        || raw.referenced_by_truncated;
    let foreign_keys = raw
        .foreign_keys
        .into_iter()
        .take(MAX_TABLE_INDEXES)
        .filter_map(|mut fk| {
            fk.direction = FkDirection::Outgoing;
            clean_fk(fk, &mut cut, &mut budget)
        })
        .collect();
    let referenced_by = raw
        .referenced_by
        .into_iter()
        .take(MAX_TABLE_INDEXES)
        .filter_map(|mut fk| {
            fk.direction = FkDirection::Incoming;
            clean_fk(fk, &mut cut, &mut budget)
        })
        .collect();

    if cut {
        warnings.push(Warning { code: WARN_TRUNCATED.to_owned(), schema: schema.display.clone(), object: name.display.clone() });
    }
    TableDescription {
        schema,
        name,
        kind: raw.kind,
        comment,
        columns,
        primary_key,
        unique_keys,
        indexes,
        foreign_keys,
        referenced_by,
        estimated_rows: raw.estimated_rows,
        warnings,
        comment_truncated,
    }
}

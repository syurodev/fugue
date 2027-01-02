//! Linear-time JSON formatting and 32 KiB bounding for `fugue_db_schema` and `fugue_db_test`.

use fugue_database::{AgentSchemaData, AgentSchemaResult, AgentTestResult, ObjectKind};
use serde::Serialize;
use serde_json::{json, Value};

use super::agent_format::envelope;

const NOTE_SCHEMAS_BYTES: &str = "Some schemas were omitted to fit the 32 KiB limit. Narrow the result with \"filter\".";
const NOTE_SCHEMAS_CATALOG: &str =
    "The 2,000-schema catalog limit was reached before \"filter\" ran, so only the first subset was searched.";
const NOTE_OBJECTS_BYTES: &str =
    "Some objects were omitted to fit the 32 KiB limit. Narrow the result with \"filter\" or pass \"table\" to describe one object.";
const NOTE_OBJECTS_CATALOG: &str =
    "The 20,000-object catalog limit was reached before \"filter\" ran, so \"filter\" only searches the returned subset; pass \"table\" directly if known.";

fn kind_word(k: ObjectKind) -> &'static str {
    match k {
        ObjectKind::Table => "table",
        ObjectKind::View => "view",
        ObjectKind::MaterializedView => "materialized_view",
        ObjectKind::Sequence => "sequence",
        ObjectKind::Function => "function",
        ObjectKind::Procedure => "procedure",
    }
}

fn contains_ci(hay: &str, needle_lower: &str) -> bool {
    needle_lower.is_empty() || hay.to_lowercase().contains(needle_lower)
}

fn json_len<T: Serialize>(v: &T) -> usize {
    serde_json::to_vec(v).map_or(usize::MAX, |b| b.len())
}

fn take_fitting<T: Serialize>(items: Vec<T>, base: usize, max_bytes: usize) -> (Vec<T>, usize, bool) {
    let mut kept = Vec::new();
    let mut used = base;
    let mut cut = false;
    for item in items {
        let sep = usize::from(!kept.is_empty());
        let cost = json_len(&item);
        if used.saturating_add(sep).saturating_add(cost) <= max_bytes {
            used = used.saturating_add(sep + cost);
            kept.push(item);
        } else {
            cut = true;
            break;
        }
    }
    (kept, used, cut)
}

#[derive(Serialize)]
struct WarningJson<'a> {
    code: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    schema: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    object: &'a str,
}

fn warnings_json(warnings: &[fugue_database::Warning]) -> (Vec<WarningJson<'_>>, bool) {
    let trunc = warnings.iter().any(|w| w.code == fugue_database::WARN_TRUNCATED);
    let list = warnings.iter().map(|w| WarningJson { code: &w.code, schema: &w.schema, object: &w.object }).collect();
    (list, trunc)
}

fn format_schemas(list: fugue_database::SchemaList, role_note: Option<String>, needle: &str, max_bytes: usize) -> (String, Value) {
    // Drop per-schema permission_denied warnings because each schema row already reports `accessible`.
    let filtered_warnings: Vec<fugue_database::Warning> =
        list.warnings.into_iter().filter(|w| !(w.code == fugue_database::WARN_PERMISSION_DENIED && !w.schema.is_empty())).collect();
    let (all_warnings, warn_trunc) = warnings_json(&filtered_warnings);
    let (warnings, _, warn_cut) = take_fitting(all_warnings, 0, max_bytes / 4);
    let items: Vec<Value> = list
        .schemas
        .into_iter()
        .filter(|s| contains_ci(&s.name.name, needle) || contains_ci(&s.name.display, needle))
        .map(|s| json!({ "name": s.name.name, "display": s.name.display, "comment": s.comment, "accessible": s.accessible }))
        .collect();
    let base_val = json!({
        "kind": "schemas",
        "database": list.database,
        "schemas": [],
        "warnings": warnings,
        "truncated": warn_trunc || warn_cut,
        "role_note": role_note.as_deref().unwrap_or(""),
        "note": NOTE_SCHEMAS_CATALOG,
    });
    let base = envelope(base_val).0.len();
    let (kept, _, cut) = take_fitting(items, base, max_bytes);
    let truncated = warn_trunc || warn_cut || cut;
    let note = if warn_trunc {
        NOTE_SCHEMAS_CATALOG
    } else if cut || warn_cut {
        NOTE_SCHEMAS_BYTES
    } else {
        ""
    };
    let data = json!({
        "kind": "schemas",
        "database": list.database,
        "schemas": kept,
        "warnings": warnings,
        "truncated": truncated,
        "role_note": role_note.unwrap_or_default(),
        "note": note,
    });
    envelope(data)
}

fn format_objects(list: fugue_database::ObjectList, role_note: Option<String>, needle: &str, max_bytes: usize) -> (String, Value) {
    let (warnings, warn_trunc) = warnings_json(&list.warnings);
    let items: Vec<Value> = list
        .objects
        .into_iter()
        .filter(|o| contains_ci(&o.name.name, needle) || contains_ci(&o.name.display, needle))
        .map(|o| json!({ "name": o.name.name, "display": o.name.display, "kind": kind_word(o.kind) }))
        .collect();
    let base_val = json!({
        "kind": "objects",
        "schema": list.schema.name,
        "objects": [],
        "warnings": warnings,
        "truncated": warn_trunc,
        "role_note": role_note.as_deref().unwrap_or(""),
        "note": NOTE_OBJECTS_CATALOG,
    });
    let base = envelope(base_val).0.len();
    let (kept, _, cut) = take_fitting(items, base, max_bytes);
    let truncated = warn_trunc || cut;
    let note = if warn_trunc {
        NOTE_OBJECTS_CATALOG
    } else if cut {
        NOTE_OBJECTS_BYTES
    } else {
        ""
    };
    let data = json!({
        "kind": "objects",
        "schema": list.schema.name,
        "objects": kept,
        "warnings": warnings,
        "truncated": truncated,
        "role_note": role_note.unwrap_or_default(),
        "note": note,
    });
    envelope(data)
}

fn cut_utf8(s: &str, limit: usize) -> &str {
    if s.len() <= limit {
        return s;
    }
    let mut end = limit;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn table_data(
    desc: &fugue_database::TableDescription,
    ddl: Option<&fugue_database::Ddl>,
    needle: &str,
    role_note: &str,
    warnings: &[WarningJson<'_>],
) -> Value {
    let cols: Vec<Value> = desc
        .columns
        .iter()
        .filter(|c| contains_ci(&c.name.name, needle) || contains_ci(&c.name.display, needle))
        .map(|c| {
            json!({
                "name": c.name.name,
                "display": c.name.display,
                "ordinal": c.ordinal,
                "type": c.col_type,
                "nullable": c.nullable,
                "has_default": c.has_default,
                "default": c.default_expression,
                "generated": c.generated,
                "comment": c.comment,
                "sensitive": c.sensitive,
            })
        })
        .collect();
    let pk = desc.primary_key.as_ref().map(|k| json!({ "name": k.name, "columns": k.columns.iter().map(|c| &c.name).collect::<Vec<_>>() }));
    let unique_keys: Vec<Value> = desc
        .unique_keys
        .iter()
        .map(|k| json!({ "name": k.name, "columns": k.columns.iter().map(|c| &c.name).collect::<Vec<_>>() }))
        .collect();
    let indexes: Vec<Value> = desc
        .indexes
        .iter()
        .map(|ix| {
            json!({
                "name": ix.name,
                "method": ix.method,
                "unique": ix.unique,
                "primary": ix.primary,
                "constraint": ix.constraint,
                "columns": ix.columns,
                "definition": ix.definition,
            })
        })
        .collect();
    let map_fk = |fk: &fugue_database::ForeignKey| {
        json!({
            "name": fk.name,
            "schema": fk.schema.name,
            "table": fk.table.name,
            "columns": fk.columns.iter().map(|c| &c.name).collect::<Vec<_>>(),
            "ref_schema": fk.ref_schema.name,
            "ref_table": fk.ref_table.name,
            "ref_columns": fk.ref_columns.iter().map(|c| &c.name).collect::<Vec<_>>(),
            "on_update": fk.on_update,
            "on_delete": fk.on_delete,
        })
    };
    let foreign_keys: Vec<Value> = desc.foreign_keys.iter().map(map_fk).collect();
    let referenced_by: Vec<Value> = desc.referenced_by.iter().map(map_fk).collect();
    let mut obj = json!({
        "kind": "table",
        "schema": desc.schema.name,
        "name": desc.name.name,
        "object_kind": kind_word(desc.kind),
        "comment": desc.comment,
        "estimated_rows": desc.estimated_rows,
        "columns": cols,
        "primary_key": pk,
        "unique_keys": unique_keys,
        "indexes": indexes,
        "foreign_keys": foreign_keys,
        "referenced_by": referenced_by,
        "warnings": warnings,
        "truncated": false,
        "role_note": role_note,
        "note": "",
    });
    if let Some(d) = ddl {
        obj["ddl"] = json!({
            "text": d.text,
            "has_hidden_characters": d.has_hidden_characters,
            "warnings": d.warnings.iter().map(|w| WarningJson { code: &w.code, schema: &w.schema, object: &w.object }).collect::<Vec<_>>(),
        });
    }
    obj
}

fn table_truncation_note(ddl_cut: bool, cols_cut: bool, other_cut: bool, catalog_cut: bool) -> String {
    let mut parts = Vec::new();
    if ddl_cut {
        parts.push("DDL was cut; set \"ddl\": false to omit it");
    }
    if cols_cut {
        parts.push("columns were cut; narrow them with \"filter\"");
    }
    if other_cut {
        parts.push("indexes, keys, or foreign keys were cut to fit 32 KiB (\"filter\" only filters columns)");
    }
    if parts.is_empty() && catalog_cut {
        parts.push("catalog limits were reached before filtering");
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("{}.", parts.join("; "))
    }
}

fn format_table(
    desc: fugue_database::TableDescription,
    ddl: Option<fugue_database::Ddl>,
    role_note: Option<String>,
    needle: &str,
    max_bytes: usize,
) -> (String, Value) {
    let (warnings, warn_trunc) = warnings_json(&desc.warnings);
    let ddl_trunc = ddl.as_ref().is_some_and(|d| d.warnings.iter().any(|w| w.code == fugue_database::WARN_TRUNCATED));
    let rn = role_note.unwrap_or_default();
    let mut val = table_data(&desc, ddl.as_ref(), needle, &rn, &warnings);
    let (mut ddl_cut, mut cols_cut, mut other_cut) = (ddl_trunc, false, false);
    if warn_trunc || ddl_trunc {
        val["truncated"] = json!(true);
        val["note"] = json!(table_truncation_note(ddl_cut, cols_cut, other_cut, warn_trunc));
    }
    let encoded = envelope(val.clone());
    if encoded.0.len() <= max_bytes {
        return encoded;
    }
    val["truncated"] = json!(true);
    // Reserve space for the final accurate note while trimming sections linearly.
    val["note"] = json!(table_truncation_note(true, true, true, warn_trunc));
    if let Some(text) = val.pointer("/ddl/text").and_then(Value::as_str).map(str::to_owned) {
        let cur = envelope(val.clone()).0.len();
        if cur > max_bytes {
            ddl_cut = true;
            let over = cur - max_bytes;
            if over >= text.len() {
                val["ddl"]["text"] = json!("");
            } else {
                val["ddl"]["text"] = json!(cut_utf8(&text, text.len() - over));
            }
        }
    }
    for key in ["referenced_by", "foreign_keys", "indexes", "unique_keys", "columns"] {
        if envelope(val.clone()).0.len() <= max_bytes {
            break;
        }
        if let Some(arr) = val.get_mut(key).and_then(Value::as_array_mut) {
            let items = std::mem::take(arr);
            let before = items.len();
            let base = envelope(val.clone()).0.len();
            let (kept, _, _) = take_fitting(items, base, max_bytes);
            if kept.len() < before {
                if key == "columns" {
                    cols_cut = true;
                } else {
                    other_cut = true;
                }
            }
            if let Some(slot) = val.get_mut(key) {
                *slot = Value::Array(kept);
            }
        }
    }
    val["note"] = json!(table_truncation_note(ddl_cut, cols_cut, other_cut, warn_trunc));
    let mut out = envelope(val.clone());
    if out.0.len() > max_bytes {
        val["comment"] = json!("");
        val["role_note"] = json!("");
        out = envelope(val);
    }
    out
}

/// Frames an [`AgentSchemaResult`] under the DB-18 envelope, bounded to `max_bytes`.
pub(crate) fn format_schema(res: AgentSchemaResult, filter: &str, max_bytes: usize) -> (String, Value) {
    let needle = filter.to_lowercase();
    match res.data {
        AgentSchemaData::Schemas(list) => format_schemas(list, res.role_note, &needle, max_bytes),
        AgentSchemaData::Objects(list) => format_objects(list, res.role_note, &needle, max_bytes),
        AgentSchemaData::Table { description, ddl } => format_table(*description, ddl, res.role_note, &needle, max_bytes),
    }
}

/// Frames an [`AgentTestResult`] under the DB-18 envelope with safe step fields only.
pub(crate) fn format_test(res: AgentTestResult) -> (String, Value) {
    let steps: Vec<Value> = res
        .steps
        .into_iter()
        .map(|s| {
            let mut obj = json!({ "name": s.name, "status": s.status });
            if let Some(c) = s.error_code {
                obj["error_code"] = json!(c.as_str());
            }
            if let Some(c) = s.tunnel_error_code {
                obj["tunnel_error_code"] = json!(c.as_str());
            }
            obj
        })
        .collect();
    envelope(json!({
        "ok": res.ok,
        "steps": steps,
        "server_version": res.server_version,
        "role_note": res.role_note.unwrap_or_default(),
    }))
}

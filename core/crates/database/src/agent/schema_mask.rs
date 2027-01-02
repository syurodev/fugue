//! Host-layer masking and truncation withholding for `fugue_db_schema` results.

use fugue_sqlclassify::{redact, redact_literals, Dialect};

use super::redact::{mask_text, AgentTextMask};
use crate::catalog::{Ddl, Ident, ObjectList, SchemaList, TableDescription, Warning};

const WITHHELD_TRUNCATED: &str = "[withheld: truncated before masking]";

pub(crate) fn unescape_sql_single(text: &str) -> Option<String> {
    if !text.contains("''") {
        return None;
    }
    Some(text.replace("''", "'"))
}

pub(crate) fn unescape_sql_backslash(text: &str) -> Option<String> {
    if !text.contains('\\') {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.peek().copied() {
                Some('\\') => {
                    let _ = chars.next();
                    out.push('\\');
                }
                Some('\'') => {
                    let _ = chars.next();
                    out.push('\'');
                }
                _ => out.push('\\'),
            },
            '\'' if chars.peek() == Some(&'\'') => {
                let _ = chars.next();
                out.push('\'');
            }
            _ => out.push(c),
        }
    }
    Some(out)
}

fn literal_looks_secret(text: &str, host_mask: Option<&AgentTextMask>) -> bool {
    let is_hit = |s: &str| !fugue_secrets::find(s).is_empty() || host_mask.is_some_and(|m| m(s) != s);
    if is_hit(text) {
        return true;
    }
    if let Some(u) = unescape_sql_single(text) {
        if is_hit(&u) {
            return true;
        }
    }
    if let Some(u) = unescape_sql_backslash(text) {
        if is_hit(&u) {
            return true;
        }
    }
    false
}

fn mask_sql(text: &str, host_mask: Option<&AgentTextMask>, has_patterns: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    let lit_masked = if has_patterns { redact_literals(text, Dialect::Postgres).0 } else { text.to_owned() };
    let sql_masked = redact(&lit_masked, Dialect::Postgres, &|s| literal_looks_secret(s, host_mask));
    // Host-built DDL/index text containing column names like `password_changed_at` can trigger
    // whole-statement withholding in `redact`; fall back to replacing every literal while keeping
    // the schema structure.
    let chosen = if sql_masked.contains("-- statement withheld") {
        if has_patterns {
            lit_masked
        } else {
            redact_literals(text, Dialect::Postgres).0
        }
    } else {
        sql_masked.into_owned()
    };
    mask_text(&chosen, host_mask)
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
    id.display = crate::catalog::display_name(&id.name);
}

fn mask_warnings(warnings: &mut [Warning], mask: Option<&AgentTextMask>) {
    for w in warnings {
        w.schema = mask_text(&w.schema, mask);
        w.object = mask_text(&w.object, mask);
    }
}

pub(super) fn mask_schema_list(list: &mut SchemaList, mask: Option<&AgentTextMask>) {
    list.database = mask_text(&list.database, mask);
    for s in &mut list.schemas {
        mask_ident(&mut s.name, mask);
        s.comment = mask_maybe_trunc(&s.comment, s.comment_truncated, mask);
    }
    mask_warnings(&mut list.warnings, mask);
}

pub(super) fn mask_object_list(list: &mut ObjectList, mask: Option<&AgentTextMask>) {
    mask_ident(&mut list.schema, mask);
    for obj in &mut list.objects {
        mask_ident(&mut obj.name, mask);
    }
    mask_warnings(&mut list.warnings, mask);
}

pub(crate) fn mask_table_desc(desc: &mut TableDescription, mask: Option<&AgentTextMask>, has_patterns: bool) {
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

pub(crate) fn mask_ddl(ddl: &mut Ddl, mask: Option<&AgentTextMask>, has_patterns: bool) {
    ddl.text = mask_sql(&ddl.text, mask, has_patterns);
    mask_warnings(&mut ddl.warnings, mask);
}

//! Pure DDL assembly and raw representation for PostgreSQL tables, views, and materialized views.
//!
//! Quotes every identifier written by Fugue from its exact server bytes, preserves view options
//! (`security_invoker`, `security_barrier`, `WITH CHECK OPTION`), `UNLOGGED`, non-default column
//! `COLLATE`, identity sequence options, owned/serial sequences, and `ENABLE`/`FORCE ROW LEVEL
//! SECURITY`. Withholds all text whenever any warning is present or total length exceeds
//! [`MAX_DDL_BYTES`].

use super::ddl::{Ddl, MAX_DDL_BYTES, WARN_DDL_UNSUPPORTED};
use super::model::{ObjectKind, Warning, MAX_CATALOG_NAME_BYTES, WARN_SKIPPED_NAME, WARN_TRUNCATED};
use super::text::{catalog_ident, display_name, hidden};

pub(crate) struct RawDdlSeqOptions {
    pub(crate) start: Vec<u8>,
    pub(crate) increment: Vec<u8>,
    pub(crate) min: Vec<u8>,
    pub(crate) max: Vec<u8>,
    pub(crate) cache: Vec<u8>,
    pub(crate) cycle: bool,
}

impl RawDdlSeqOptions {
    pub(crate) fn byte_len(&self) -> usize {
        self.start.len() + self.increment.len() + self.min.len() + self.max.len() + self.cache.len()
    }
}

pub(crate) struct RawDdlOwnedSeq {
    pub(crate) schema: Vec<u8>,
    pub(crate) name: Vec<u8>,
    pub(crate) data_type: Vec<u8>,
    pub(crate) opts: RawDdlSeqOptions,
    pub(crate) owner_col: Vec<u8>,
}

impl RawDdlOwnedSeq {
    pub(crate) fn byte_len(&self) -> usize {
        self.schema.len() + self.name.len() + self.data_type.len() + self.opts.byte_len() + self.owner_col.len()
    }
}

pub(crate) struct RawDdlColumn {
    pub(crate) name: Vec<u8>,
    pub(crate) col_type: Vec<u8>,
    pub(crate) nullable: bool,
    pub(crate) default_expr: Vec<u8>,
    pub(crate) has_default: bool,
    pub(crate) identity: Vec<u8>,
    pub(crate) generated: Vec<u8>,
    pub(crate) coll_schema: Vec<u8>,
    pub(crate) coll_name: Vec<u8>,
    pub(crate) identity_seq: Option<RawDdlSeqOptions>,
}

impl RawDdlColumn {
    pub(crate) fn byte_len(&self) -> usize {
        self.name.len()
            + self.col_type.len()
            + self.default_expr.len()
            + self.identity.len()
            + self.generated.len()
            + self.coll_schema.len()
            + self.coll_name.len()
            + self.identity_seq.as_ref().map_or(0, RawDdlSeqOptions::byte_len)
    }
}

pub(crate) struct RawDdl {
    pub(crate) schema: Vec<u8>,
    pub(crate) table: Vec<u8>,
    pub(crate) kind: ObjectKind,
    pub(crate) relpersistence: Vec<u8>,
    pub(crate) row_security: bool,
    pub(crate) force_row_security: bool,
    pub(crate) reloptions: Vec<Vec<u8>>,
    pub(crate) view_def: Vec<u8>,
    pub(crate) columns: Vec<RawDdlColumn>,
    pub(crate) constraints: Vec<(Vec<u8>, Vec<u8>)>,
    pub(crate) owned_seqs: Vec<RawDdlOwnedSeq>,
    pub(crate) indexes: Vec<Vec<u8>>,
    pub(crate) warnings: Vec<Warning>,
}

/// Running byte budget shared across every definition read of one `TableDdl` call.
pub(crate) struct DdlBudget {
    left: usize,
    over: bool,
}

impl DdlBudget {
    pub(crate) fn new(limit: usize) -> Self {
        Self { left: limit, over: false }
    }

    pub(crate) fn is_over(&self) -> bool {
        self.over
    }

    pub(crate) fn left(&self) -> usize {
        self.left
    }

    pub(crate) fn mark_over(&mut self) {
        self.over = true;
    }

    pub(crate) fn text_cap(&self) -> String {
        self.left.saturating_add(1).to_string()
    }

    pub(crate) fn take(&mut self, n: usize) -> bool {
        if self.over || n > self.left {
            self.over = true;
            return false;
        }
        self.left -= n;
        true
    }
}

pub(crate) fn ddl_warn(code: &str, schema: &str, table: &str) -> Warning {
    Warning { code: code.to_owned(), schema: display_name(schema), object: display_name(table) }
}

/// Quotes a PostgreSQL identifier using double quotes with embedded quotes doubled.
pub(crate) fn quote_pg(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Reports whether `s` holds any hidden character other than `\n` or `\t`.
pub(crate) fn has_hidden_non_ws(s: &str) -> bool {
    s.chars().any(|c| c != '\n' && c != '\t' && hidden(c))
}

fn exact_ident<'a>(raw: &'a [u8], schema: &str, table: &str, warnings: &mut Vec<Warning>) -> Option<&'a str> {
    if catalog_ident(raw).is_none() || raw.len() > MAX_CATALOG_NAME_BYTES {
        warnings.push(ddl_warn(WARN_SKIPPED_NAME, schema, table));
        return None;
    }
    std::str::from_utf8(raw).ok()
}

fn exact_sql_part<'a>(raw: &'a [u8], schema: &str, table: &str, warnings: &mut Vec<Warning>) -> Option<&'a str> {
    if raw.len() > MAX_DDL_BYTES {
        warnings.push(ddl_warn(WARN_TRUNCATED, schema, table));
        return None;
    }
    if raw.contains(&0) {
        warnings.push(ddl_warn(WARN_SKIPPED_NAME, schema, table));
        return None;
    }
    match std::str::from_utf8(raw) {
        Ok(s) => Some(s),
        Err(_) => {
            warnings.push(ddl_warn(WARN_SKIPPED_NAME, schema, table));
            None
        }
    }
}

fn format_seq_opts(opts: &RawDdlSeqOptions, schema: &str, table: &str, warnings: &mut Vec<Warning>) -> Option<String> {
    let inc = exact_sql_part(&opts.increment, schema, table, warnings)?;
    let min = exact_sql_part(&opts.min, schema, table, warnings)?;
    let max = exact_sql_part(&opts.max, schema, table, warnings)?;
    let start = exact_sql_part(&opts.start, schema, table, warnings)?;
    let cache = exact_sql_part(&opts.cache, schema, table, warnings)?;
    let cycle = if opts.cycle { "CYCLE" } else { "NO CYCLE" };
    Some(format!("INCREMENT BY {inc} MINVALUE {min} MAXVALUE {max} START WITH {start} CACHE {cache} {cycle}"))
}

fn build_owned_seq(
    seq: &RawDdlOwnedSeq,
    table_qualified: &str,
    schema: &str,
    table: &str,
    warnings: &mut Vec<Warning>,
) -> Option<(String, String)> {
    let sn = exact_ident(&seq.schema, schema, table, warnings)?;
    let name = exact_ident(&seq.name, schema, table, warnings)?;
    let dtype = exact_sql_part(&seq.data_type, schema, table, warnings)?;
    let owner = exact_ident(&seq.owner_col, schema, table, warnings)?;
    let opts = format_seq_opts(&seq.opts, schema, table, warnings)?;
    let sq = format!("{}.{}", quote_pg(sn), quote_pg(name));
    let create = format!("CREATE SEQUENCE {sq} AS {dtype} {opts};\n");
    let alter = format!("ALTER SEQUENCE {sq} OWNED BY {table_qualified}.{};\n", quote_pg(owner));
    Some((create, alter))
}

fn is_bare_option_key(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
}

fn format_view_opt_value(val: &str) -> String {
    if !val.is_empty() && val.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.') {
        val.to_owned()
    } else {
        format!("'{}'", val.replace('\'', "''"))
    }
}

fn parse_view_options(
    reloptions: &[Vec<u8>],
    schema: &str,
    table: &str,
    warnings: &mut Vec<Warning>,
) -> (Vec<String>, Option<&'static str>) {
    let mut with_opts = Vec::with_capacity(reloptions.len());
    let mut check_opt = None;
    for raw_opt in reloptions {
        let Some(opt) = exact_sql_part(raw_opt, schema, table, warnings) else {
            continue;
        };
        let Some((key, val)) = opt.split_once('=') else {
            warnings.push(ddl_warn(WARN_DDL_UNSUPPORTED, schema, table));
            continue;
        };
        if !is_bare_option_key(key) {
            warnings.push(ddl_warn(WARN_DDL_UNSUPPORTED, schema, table));
            continue;
        }
        if key == "check_option" {
            match val {
                "local" => check_opt = Some("LOCAL"),
                "cascaded" => check_opt = Some("CASCADED"),
                _ => warnings.push(ddl_warn(WARN_DDL_UNSUPPORTED, schema, table)),
            }
        } else {
            with_opts.push(format!("{key} = {}", format_view_opt_value(val)));
        }
    }
    (with_opts, check_opt)
}

fn build_view_ddl(raw: &RawDdl, qualified: &str, schema: &str, table: &str, warnings: &mut Vec<Warning>) -> Option<String> {
    let body = exact_sql_part(&raw.view_def, schema, table, warnings)?;
    let trimmed = body.trim().trim_end_matches(';').trim_end();
    if raw.kind == ObjectKind::MaterializedView {
        return Some(format!("CREATE MATERIALIZED VIEW {qualified} AS\n{trimmed};\n"));
    }
    let (with_opts, check_opt) = parse_view_options(&raw.reloptions, schema, table, warnings);
    let with_clause = if with_opts.is_empty() { String::new() } else { format!(" WITH ({})", with_opts.join(", ")) };
    let check_clause = match check_opt {
        Some(mode) => format!("\nWITH {mode} CHECK OPTION"),
        None => String::new(),
    };
    Some(format!("CREATE VIEW {qualified}{with_clause} AS\n{trimmed}{check_clause};\n"))
}

fn build_table_ddl(raw: &RawDdl, qualified: &str, schema: &str, table: &str, warnings: &mut Vec<Warning>) -> String {
    let mut seq_creates = Vec::with_capacity(raw.owned_seqs.len());
    let mut seq_alters = Vec::with_capacity(raw.owned_seqs.len());
    for seq in &raw.owned_seqs {
        if let Some((create, alter)) = build_owned_seq(seq, qualified, schema, table, warnings) {
            seq_creates.push(create);
            seq_alters.push(alter);
        }
    }
    let mut lines = Vec::with_capacity(raw.columns.len() + raw.constraints.len());
    for col in &raw.columns {
        if let Some(line) = build_column_line(col, schema, table, warnings) {
            lines.push(format!("    {line}"));
        }
    }
    for (name_raw, def_raw) in &raw.constraints {
        if let (Some(cname), Some(cdef)) =
            (exact_ident(name_raw, schema, table, warnings), exact_sql_part(def_raw, schema, table, warnings))
        {
            lines.push(format!("    CONSTRAINT {} {cdef}", quote_pg(cname)));
        }
    }
    let unlogged = if raw.relpersistence == b"u" { "UNLOGGED " } else { "" };
    let mut out = String::new();
    for create in seq_creates {
        out.push_str(&create);
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(&format!("CREATE {unlogged}TABLE {qualified} (\n{}\n);\n", lines.join(",\n")));
    if !seq_alters.is_empty() {
        out.push('\n');
        for alter in seq_alters {
            out.push_str(&alter);
        }
    }
    out
}

fn build_column_line(col: &RawDdlColumn, schema: &str, table: &str, warnings: &mut Vec<Warning>) -> Option<String> {
    let cname = exact_ident(&col.name, schema, table, warnings)?;
    let ctype = exact_sql_part(&col.col_type, schema, table, warnings)?;
    let default_expr = exact_sql_part(&col.default_expr, schema, table, warnings)?;
    let mut line = format!("{} {ctype}", quote_pg(cname));
    if !col.coll_name.is_empty() {
        let cs = exact_ident(&col.coll_schema, schema, table, warnings)?;
        let cn = exact_ident(&col.coll_name, schema, table, warnings)?;
        line.push_str(&format!(" COLLATE {}.{}", quote_pg(cs), quote_pg(cn)));
    }
    let gen_flag = col.generated.as_slice();
    let id_flag = col.identity.as_slice();
    if gen_flag == b"s" {
        line.push_str(&format!(" GENERATED ALWAYS AS ({default_expr}) STORED"));
    } else if gen_flag == b"v" {
        line.push_str(&format!(" GENERATED ALWAYS AS ({default_expr}) VIRTUAL"));
    } else if id_flag == b"a" || id_flag == b"d" {
        let mode = if id_flag == b"a" { "ALWAYS" } else { "BY DEFAULT" };
        line.push_str(&format!(" GENERATED {mode} AS IDENTITY"));
        if let Some(opts) = &col.identity_seq {
            let formatted = format_seq_opts(opts, schema, table, warnings)?;
            line.push_str(&format!(" ({formatted})"));
        }
    }
    if !col.nullable {
        line.push_str(" NOT NULL");
    }
    if col.has_default && gen_flag.is_empty() && id_flag.is_empty() {
        line.push_str(&format!(" DEFAULT {default_expr}"));
    }
    Some(line)
}

/// Assembles the final `Ddl` from raw parts, withholding text on any warning or cap overflow.
pub(crate) fn build_ddl(mut raw: RawDdl) -> Ddl {
    let schema_disp = String::from_utf8_lossy(&raw.schema).into_owned();
    let table_disp = String::from_utf8_lossy(&raw.table).into_owned();
    let mut warnings = std::mem::take(&mut raw.warnings);
    if !warnings.is_empty() {
        return Ddl { text: String::new(), has_hidden_characters: false, warnings };
    }
    let Some(schema) = exact_ident(&raw.schema, &schema_disp, &table_disp, &mut warnings) else {
        return Ddl { text: String::new(), has_hidden_characters: false, warnings };
    };
    let Some(table) = exact_ident(&raw.table, &schema_disp, &table_disp, &mut warnings) else {
        return Ddl { text: String::new(), has_hidden_characters: false, warnings };
    };
    let qualified = format!("{}.{}", quote_pg(schema), quote_pg(table));
    let mut text = if matches!(raw.kind, ObjectKind::View | ObjectKind::MaterializedView) {
        let Some(v) = build_view_ddl(&raw, &qualified, schema, table, &mut warnings) else {
            return Ddl { text: String::new(), has_hidden_characters: false, warnings };
        };
        v
    } else {
        build_table_ddl(&raw, &qualified, schema, table, &mut warnings)
    };
    for ix_raw in &raw.indexes {
        if let Some(ix_def) = exact_sql_part(ix_raw, schema, table, &mut warnings) {
            text.push('\n');
            text.push_str(ix_def);
            text.push_str(";\n");
        }
    }
    if raw.kind == ObjectKind::Table {
        if raw.row_security {
            text.push_str(&format!("\nALTER TABLE {qualified} ENABLE ROW LEVEL SECURITY;\n"));
        }
        if raw.force_row_security {
            text.push_str(&format!("ALTER TABLE {qualified} FORCE ROW LEVEL SECURITY;\n"));
        }
    }
    if text.len() > MAX_DDL_BYTES {
        warnings.push(ddl_warn(WARN_TRUNCATED, schema, table));
    }
    if !warnings.is_empty() {
        return Ddl { text: String::new(), has_hidden_characters: false, warnings };
    }
    let has_hidden_characters = has_hidden_non_ws(&text);
    Ddl { text, has_hidden_characters, warnings }
}

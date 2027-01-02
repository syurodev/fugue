//! Streaming row formatters for CSV, TSV, JSON, Markdown, and PostgreSQL SQL INSERT exports.
//!
//! Matches Go's `export_format.go`, except JSON uses standard `serde_json` escaping (no HTML
//! escaping) and SQL INSERT leaves a numeric cell unquoted only when it is a plain decimal.

use std::collections::HashSet;

use fugue_platform::errcode::{Code, Error};

use crate::export::format_escape::{cell_text, neutralize, push_csv_field, push_md_escaped, push_sql_literal, push_tsv_escaped};
use crate::export::{ExportFormat, MAX_EXPORT_BYTES};
use crate::pg::value::{DbValue, DbValueKind, ResultColumn};
use crate::session::browse::quote_pg_ident;

const FLUSH_THRESHOLD_BYTES: usize = 64 * 1024;
const SQL_NULL: &str = "NULL";

fn err_too_large() -> Error {
    Error::new(Code::DatabaseExportTooLarge, "the export is larger than 4 GiB")
}

/// Formats rows into bounded byte chunks while enforcing [`MAX_EXPORT_BYTES`].
pub(crate) struct ExportFormatter {
    format: ExportFormat,
    omit_header: bool,
    sql_table: Vec<String>,
    sql_prefix: String,
    json_keys: Vec<String>,
    buf: Vec<u8>,
    scratch: String,
    bytes: i64,
    max_bytes: i64,
    rows: i64,
}

impl ExportFormatter {
    pub(crate) fn new(format: ExportFormat, omit_header: bool, sql_table: Vec<String>) -> Self {
        Self::with_limit(format, omit_header, sql_table, MAX_EXPORT_BYTES)
    }

    pub(crate) fn with_limit(format: ExportFormat, omit_header: bool, sql_table: Vec<String>, max_bytes: i64) -> Self {
        Self {
            format,
            omit_header,
            sql_table,
            sql_prefix: String::new(),
            json_keys: Vec::new(),
            buf: Vec::with_capacity(FLUSH_THRESHOLD_BYTES),
            scratch: String::with_capacity(512),
            bytes: 0,
            max_bytes,
            rows: 0,
        }
    }

    pub(crate) fn rows(&self) -> i64 {
        self.rows
    }

    pub(crate) fn bytes(&self) -> i64 {
        self.bytes
    }

    fn commit_scratch(&mut self) -> Result<(), Error> {
        let len = i64::try_from(self.scratch.len()).map_err(|_| err_too_large())?;
        let next = self.bytes.checked_add(len).ok_or_else(err_too_large)?;
        if next > self.max_bytes {
            return Err(err_too_large());
        }
        self.bytes = next;
        self.buf.extend_from_slice(self.scratch.as_bytes());
        self.scratch.clear();
        Ok(())
    }

    pub(crate) fn header(&mut self, cols: &[ResultColumn]) -> Result<(), Error> {
        self.scratch.clear();
        match self.format {
            ExportFormat::Csv if !self.omit_header => {
                for (i, col) in cols.iter().enumerate() {
                    if i > 0 {
                        self.scratch.push(',');
                    }
                    let cell = neutralize(DbValueKind::Text, &col.name);
                    push_csv_field(&mut self.scratch, &cell);
                }
                self.scratch.push('\n');
            }
            ExportFormat::Tsv if !self.omit_header => {
                for (i, col) in cols.iter().enumerate() {
                    if i > 0 {
                        self.scratch.push('\t');
                    }
                    let cell = neutralize(DbValueKind::Text, &col.name);
                    push_tsv_escaped(&mut self.scratch, &cell);
                }
                self.scratch.push('\n');
            }
            ExportFormat::Json => {
                self.prepare_json_keys(cols)?;
                self.scratch.push('[');
            }
            ExportFormat::Markdown => {
                self.scratch.push_str("| ");
                for (i, col) in cols.iter().enumerate() {
                    if i > 0 {
                        self.scratch.push_str(" | ");
                    }
                    push_md_escaped(&mut self.scratch, &col.name);
                }
                self.scratch.push_str(" |\n| ");
                for i in 0..cols.len() {
                    if i > 0 {
                        self.scratch.push_str(" | ");
                    }
                    self.scratch.push_str("---");
                }
                self.scratch.push_str(" |\n");
            }
            ExportFormat::Sql => {
                let table = self.sql_table.iter().map(|p| quote_pg_ident(p)).collect::<Vec<_>>().join(".");
                let col_list = cols.iter().map(|c| quote_pg_ident(&c.name)).collect::<Vec<_>>().join(", ");
                self.sql_prefix = format!("INSERT INTO {table} ({col_list}) VALUES (");
            }
            ExportFormat::Csv | ExportFormat::Tsv | ExportFormat::Unspecified => {}
        }
        self.commit_scratch()
    }

    fn prepare_json_keys(&mut self, cols: &[ResultColumn]) -> Result<(), Error> {
        let used: HashSet<&str> = cols.iter().map(|c| c.name.as_str()).collect();
        let mut taken: HashSet<String> = HashSet::with_capacity(cols.len());
        self.json_keys.clear();
        self.json_keys.reserve(cols.len());
        for col in cols {
            let mut name = col.name.clone();
            let mut n = 2usize;
            while taken.contains(&name) {
                let cand = format!("{}_{n}", col.name);
                if !taken.contains(&cand) && !used.contains(cand.as_str()) {
                    name = cand;
                }
                n += 1;
            }
            let encoded = serde_json::to_string(&name).map_err(|err| Error::wrap(Code::Internal, "encode export column", err))?;
            taken.insert(name);
            self.json_keys.push(encoded);
        }
        Ok(())
    }

    pub(crate) fn row(&mut self, vals: &[DbValue]) -> Result<(), Error> {
        self.scratch.clear();
        match self.format {
            ExportFormat::Csv => {
                for (i, v) in vals.iter().enumerate() {
                    if i > 0 {
                        self.scratch.push(',');
                    }
                    let text = cell_text(v);
                    let cell = neutralize(v.kind, &text);
                    push_csv_field(&mut self.scratch, &cell);
                }
                self.scratch.push('\n');
            }
            ExportFormat::Tsv => {
                for (i, v) in vals.iter().enumerate() {
                    if i > 0 {
                        self.scratch.push('\t');
                    }
                    let text = cell_text(v);
                    let cell = neutralize(v.kind, &text);
                    push_tsv_escaped(&mut self.scratch, &cell);
                }
                self.scratch.push('\n');
            }
            ExportFormat::Json => {
                if self.rows > 0 {
                    self.scratch.push(',');
                }
                self.scratch.push_str("\n{");
                for (i, v) in vals.iter().enumerate() {
                    if i > 0 {
                        self.scratch.push(',');
                    }
                    self.scratch.push_str(&self.json_keys[i]);
                    self.scratch.push(':');
                    match v.kind {
                        DbValueKind::Null => self.scratch.push_str("null"),
                        DbValueKind::Bool => self.scratch.push_str(if v.bool_value { "true" } else { "false" }),
                        DbValueKind::Int => self.scratch.push_str(&v.int_value.to_string()),
                        _ => {
                            let encoded =
                                serde_json::to_string(&v.text).map_err(|err| Error::wrap(Code::Internal, "encode export value", err))?;
                            self.scratch.push_str(&encoded);
                        }
                    }
                }
                self.scratch.push('}');
            }
            ExportFormat::Markdown => {
                self.scratch.push_str("| ");
                for (i, v) in vals.iter().enumerate() {
                    if i > 0 {
                        self.scratch.push_str(" | ");
                    }
                    if v.kind == DbValueKind::Null {
                        self.scratch.push_str(SQL_NULL);
                    } else {
                        let text = cell_text(v);
                        push_md_escaped(&mut self.scratch, &text);
                    }
                }
                self.scratch.push_str(" |\n");
            }
            ExportFormat::Sql => {
                self.scratch.push_str(&self.sql_prefix);
                for (i, v) in vals.iter().enumerate() {
                    if i > 0 {
                        self.scratch.push_str(", ");
                    }
                    push_sql_literal(&mut self.scratch, v);
                }
                self.scratch.push_str(");\n");
            }
            ExportFormat::Unspecified => {}
        }
        self.rows += 1;
        self.commit_scratch()
    }

    pub(crate) fn footer(&mut self) -> Result<(), Error> {
        self.scratch.clear();
        if self.format == ExportFormat::Json {
            self.scratch.push_str(if self.rows == 0 { "]\n" } else { "\n]\n" });
        }
        self.commit_scratch()
    }

    pub(crate) fn take_chunk(&mut self) -> Option<Vec<u8>> {
        if self.buf.len() >= FLUSH_THRESHOLD_BYTES {
            let cap = self.buf.len();
            Some(std::mem::replace(&mut self.buf, Vec::with_capacity(cap.min(FLUSH_THRESHOLD_BYTES))))
        } else {
            None
        }
    }

    pub(crate) fn drain_remaining(&mut self) -> Option<Vec<u8>> {
        if self.buf.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.buf))
        }
    }
}

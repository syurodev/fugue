//! Data tables read from the text a tool wrote: `{"columns": [...], "rows": [...]}` or a non-empty
//! array of objects with the same keys. Every reader is total: a text that is not the shape is simply
//! not a table.
//!
//! A cell shares its text with its JSON copy, and the cells of one column name share one text, so a
//! table costs about what its source does however often a name repeats.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use super::guard::{MAX_COPY_BYTES, MAX_INDENT_BYTES, MAX_TABLE_COLUMNS};
use super::MAX_NESTING;
use crate::json::{depth_within, indent, quote, stream_object, strip_space, Type, Value};
use crate::text::opaque_debug;

/// The rows of a table a body carries.
pub const MAX_TABLE_ROWS: usize = 100;

/// The JSON type of a cell; it serializes as the host's number.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum CellKind {
    /// `null` or missing.
    #[default]
    Null = 1,
    /// A boolean.
    Bool = 2,
    /// A number.
    Number = 3,
    /// A string.
    String = 4,
    /// An object or array.
    Json = 5,
}

#[cfg(test)]
impl serde::Serialize for CellKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

/// One cell as displayed: a null reads `NULL`, a string is itself, a number or boolean is its JSON
/// text and an object or array its compact JSON.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
pub struct TableCell {
    /// The JSON type.
    pub kind: CellKind,
    /// The displayed text.
    #[cfg_attr(test, serde(serialize_with = "crate::tests::shared_text"))]
    pub text: Arc<str>,
    /// The cell as JSON, for the JSON copy.
    #[cfg_attr(test, serde(skip))]
    raw: Arc<str>,
}

/// Columns and at most [`MAX_TABLE_ROWS`] rows.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<TableCell>>,
    /// What the payload holds: `columns` keeps the first of them and `rows` at most the row cap.
    pub total_columns: usize,
    pub total_rows: usize,
    /// Rows were left out.
    pub truncated: bool,
}

opaque_debug!(TableCell, Table);

/// An object with its keys in the order the text gave them; a repeated key keeps its first place and
/// its last value.
struct Object<'a> {
    keys: Vec<Cow<'a, str>>,
    values: HashMap<Cow<'a, str>, Value<'a>>,
}

fn parse_object(text: &str) -> Option<Object<'_>> {
    let mut object = Object { keys: Vec::new(), values: HashMap::new() };
    for (key, value) in stream_object(text)? {
        if object.values.insert(key.clone(), value).is_none() {
            object.keys.push(key);
        }
    }
    Some(object)
}

fn cell(kind: CellKind, text: impl Into<Arc<str>>, raw: impl Into<Arc<str>>) -> TableCell {
    TableCell { kind, text: text.into(), raw: raw.into() }
}

/// A cell whose text is its JSON.
fn plain_cell(kind: CellKind, json: &str) -> TableCell {
    let text: Arc<str> = json.into();
    TableCell { kind, text: Arc::clone(&text), raw: text }
}

fn cell_of(value: Option<Value<'_>>) -> TableCell {
    let Some(value) = value.filter(|value| !value.is_null()) else { return cell(CellKind::Null, "NULL", "null") };
    match value.kind() {
        Type::Bool => plain_cell(CellKind::Bool, value.raw()),
        Type::Number => plain_cell(CellKind::Number, value.raw()),
        Type::String => cell(CellKind::String, value.string().unwrap_or_default().as_ref(), value.raw()),
        _ => plain_cell(CellKind::Json, &strip_space(value)),
    }
}

/// The cells of one row, by column name. A name that repeats is read once and shared.
fn record_row(object: &Object<'_>, columns: &[String]) -> Vec<TableCell> {
    let mut seen: HashMap<&str, TableCell> = HashMap::new();
    columns
        .iter()
        .map(|column| seen.entry(column.as_str()).or_insert_with(|| cell_of(object.values.get(column.as_str()).copied())).clone())
        .collect()
}

fn new_table(mut columns: Vec<String>, total_columns: usize, total_rows: usize, max_rows: usize) -> Table {
    columns.truncate(MAX_TABLE_COLUMNS);
    Table { columns, rows: Vec::new(), total_columns, total_rows, truncated: total_rows > max_rows }
}

/// Detects the tabular shapes. `max_rows` caps the rows kept; `total_rows` counts them all.
pub fn parse_tabular(text: &str, max_rows: usize) -> Option<Table> {
    let trimmed = text.trim();
    if trimmed.is_empty() || !depth_within(trimmed, MAX_NESTING) {
        return None;
    }
    match trimmed.as_bytes().first() {
        Some(b'[') => table_from_objects(Value::exact(trimmed)?, max_rows),
        Some(b'{') => table_from_explicit(&parse_object(trimmed)?, max_rows),
        _ => None,
    }
}

fn table_from_objects(items: Value<'_>, max_rows: usize) -> Option<Table> {
    let head = parse_object(items.elements().next()?.raw()).filter(|head| !head.keys.is_empty())?;
    let columns: Vec<String> = head.keys.iter().take(MAX_TABLE_COLUMNS).map(|key| key.to_string()).collect();
    let mut rows = Vec::new();
    let mut total = 0usize;
    for item in items.elements() {
        // Every item is an object with the keys of the first.
        let object = parse_object(item.raw())?;
        if object.keys.len() != head.keys.len() || !head.keys.iter().all(|key| object.values.contains_key(key)) {
            return None;
        }
        if total < max_rows {
            rows.push(record_row(&object, &columns));
        }
        total += 1;
    }
    Some(Table { rows, ..new_table(columns, head.keys.len(), total, max_rows) })
}

/// The `columns` array: at least one name, every one a string. It keeps the first names and only
/// counts the rest; the count comes with them.
fn explicit_columns(value: Value<'_>) -> Option<(Vec<String>, usize)> {
    if value.kind() != Type::Array {
        return None;
    }
    let mut columns = Vec::new();
    let mut total = 0usize;
    for name in value.elements() {
        let name = name.string()?;
        if total < MAX_TABLE_COLUMNS {
            columns.push(name.into_owned());
        }
        total += 1;
    }
    (total > 0).then_some((columns, total))
}

fn table_from_explicit(object: &Object<'_>, max_rows: usize) -> Option<Table> {
    let (columns, total_columns) = explicit_columns(*object.values.get("columns")?)?;
    let rows = *object.values.get("rows").filter(|rows| rows.kind() == Type::Array)?;
    let (mut total, mut arrays, mut objects) = (0usize, 0usize, 0usize);
    for row in rows.elements() {
        total += 1;
        arrays += usize::from(row.kind() == Type::Array);
        objects += usize::from(row.kind() == Type::Object);
    }
    if total > 0 && arrays != total && objects != total {
        return None;
    }
    let mut table = new_table(columns, total_columns, total, max_rows);
    for row in rows.elements().take(max_rows) {
        let cells = if arrays == total {
            let mut cells = row.elements();
            table.columns.iter().map(|_| cell_of(cells.next())).collect()
        } else {
            record_row(&parse_object(row.raw())?, &table.columns)
        };
        table.rows.push(cells);
    }
    Some(table)
}

/// A CSV field, quoted when it holds a comma, a quote or a line break. `false` when the text passed
/// `limit` bytes.
fn push_field(out: &mut String, field: &str, limit: usize) -> bool {
    if out.len().saturating_add(field.len()) > limit {
        return false;
    }
    if field.contains([',', '"', '\r', '\n']) {
        out.push('"');
        out.push_str(&field.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(field);
    }
    out.len() <= limit
}

fn push_record<'a>(out: &mut String, fields: impl Iterator<Item = &'a str>, limit: usize) -> bool {
    for (i, field) in fields.enumerate() {
        if i > 0 {
            out.push(',');
        }
        if !push_field(out, field, limit) {
            return false;
        }
    }
    true
}

fn push_bounded(out: &mut String, text: &str, limit: usize) -> Option<()> {
    (out.len().saturating_add(text.len()) <= limit).then(|| out.push_str(text))
}

impl Table {
    /// Masks the protected values of the decoded names and cells. A cell that changes becomes a
    /// string, and its JSON copy follows. Cells that share a text are masked once and share it
    /// again.
    pub(crate) fn redact(&mut self, mask: impl Fn(&str) -> Option<String>) {
        // A text and what it became; the key keeps the old text alive, so no address is reused.
        let mut seen: HashMap<*const u8, (Arc<str>, Option<TableCell>)> = HashMap::new();
        for cell in self.rows.iter_mut().flatten() {
            let (_, masked) = seen.entry(cell.text.as_ptr()).or_insert_with(|| {
                let masked = mask(&cell.text).map(|text| {
                    let raw = quote(&text);
                    self::cell(CellKind::String, text, raw)
                });
                (Arc::clone(&cell.text), masked)
            });
            if let Some(masked) = masked {
                *cell = masked.clone();
            }
        }
        for column in &mut self.columns {
            if let Some(masked) = mask(column) {
                *column = masked;
            }
        }
    }

    /// The table as RFC 4180 text, the header first; a null is an empty field. `None` when the text
    /// would pass `limit` bytes.
    pub fn csv(&self, limit: usize) -> Option<String> {
        let mut out = String::new();
        if !push_record(&mut out, self.columns.iter().map(String::as_str), limit) {
            return None;
        }
        for row in &self.rows {
            push_bounded(&mut out, "\n", limit)?;
            let fields = row.iter().map(|cell| if cell.kind == CellKind::Null { "" } else { &*cell.text });
            if !push_record(&mut out, fields, limit) {
                return None;
            }
        }
        Some(out)
    }

    /// The rows as an indented array of records keyed by column; `None` when the text would pass
    /// `limit` bytes.
    pub fn json(&self, limit: usize) -> Option<String> {
        let names: Vec<String> = self.columns.iter().map(|column| quote(column)).collect();
        let mut out = String::from("[");
        for (r, row) in self.rows.iter().enumerate() {
            push_bounded(&mut out, if r > 0 { ",{" } else { "{" }, limit)?;
            for (c, (name, cell)) in names.iter().zip(row).enumerate() {
                push_bounded(&mut out, if c > 0 { "," } else { "" }, limit)?;
                push_bounded(&mut out, name, limit)?;
                push_bounded(&mut out, ":", limit)?;
                push_bounded(&mut out, &cell.raw, limit)?;
            }
            push_bounded(&mut out, "}", limit)?;
        }
        push_bounded(&mut out, "]", limit)?;
        indent(&out, limit)
    }

    pub(crate) fn copies(&self) -> (Option<String>, Option<String>) {
        (self.csv(MAX_COPY_BYTES), self.json(MAX_COPY_BYTES))
    }
}

/// `text` re-indented when it is one JSON value that nests at most 64 deep and indents to at most
/// 1 MiB; `None` otherwise, and the text then reads as plain text.
pub fn pretty_json(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || !depth_within(trimmed, MAX_NESTING) {
        return None;
    }
    Value::exact(trimmed)?;
    indent(trimmed, MAX_INDENT_BYTES)
}

//! Pure DB-14 cell formatting, numeric detection, outgoing FK jump eligibility, and `DbFkJump` building (FUG-531).
//!
//! What to keep:
//! - Zero SQL is built here.
//! - NULL (`CellTone::Null`) and empty string (`CellTone::Empty`) are strictly distinct.
//! - Outgoing FK arrow is suppressed when ANY column of that key is NULL or cut (`truncated`).

use std::borrow::Cow;

use fugue_store::{DbFkJump, DbForeignKey, DbResultColumn, DbRow, DbTableDescription, DbValue, DbValueKind};
use ui_kit::{CellTone, GridCell};

/// Formats one typed cell for `ui_kit::DataGrid`.
pub fn format_cell(value: &DbValue, jump: bool) -> GridCell<'_> {
    let mut cell = match value.kind {
        DbValueKind::Null => GridCell::new(Cow::Borrowed(""), CellTone::Null),
        DbValueKind::Bool => GridCell::new(Cow::Borrowed(if value.bool_value { "true" } else { "false" }), CellTone::Normal),
        DbValueKind::Int => GridCell::new(Cow::Owned(value.int_value.to_string()), CellTone::Number),
        DbValueKind::BigInt | DbValueKind::Decimal | DbValueKind::Float => {
            GridCell::new(Cow::Borrowed(value.text.as_str()), CellTone::Number)
        }
        DbValueKind::Text if value.text.is_empty() && !value.truncated => GridCell::new(Cow::Borrowed(""), CellTone::Empty),
        DbValueKind::Binary => {
            let preview = if value.text.is_empty() {
                format!("0x ({} B)", value.length.max(0))
            } else {
                format!("0x{} ({} B)", value.text, value.length.max(0))
            };
            GridCell::new(Cow::Owned(preview), CellTone::Muted)
        }
        DbValueKind::Text
        | DbValueKind::Date
        | DbValueKind::Time
        | DbValueKind::Timestamp
        | DbValueKind::Json
        | DbValueKind::Other
        | DbValueKind::Unknown => GridCell::new(Cow::Borrowed(value.text.as_str()), CellTone::Normal),
    };
    cell.cut = value.truncated;
    cell.jump = jump;
    cell
}

/// True when a column's declared SQL type is numeric (right-aligns header and cells).
pub fn is_numeric_type(type_name: &str) -> bool {
    let lower = type_name.to_ascii_lowercase();
    let base = lower.split('(').next().unwrap_or(&lower).trim();
    matches!(
        base,
        "smallint"
            | "int2"
            | "integer"
            | "int"
            | "int4"
            | "bigint"
            | "int8"
            | "numeric"
            | "decimal"
            | "real"
            | "float4"
            | "double precision"
            | "float8"
            | "smallserial"
            | "serial"
            | "bigserial"
            | "money"
            | "oid"
    )
}

/// Resolves the `DbValue`s of `fk.columns` in key order. Returns `None` if any column is missing, NULL, or cut.
pub fn fk_values<'a>(fk: &DbForeignKey, row: &'a DbRow, columns: &[DbResultColumn]) -> Option<Vec<&'a DbValue>> {
    if fk.columns.is_empty() {
        return None;
    }
    let mut values = Vec::with_capacity(fk.columns.len());
    for key_col in &fk.columns {
        let idx = columns.iter().position(|c| c.name == key_col.name)?;
        let cell = row.cells.get(idx)?;
        if cell.kind == DbValueKind::Null || cell.truncated {
            return None;
        }
        values.push(cell);
    }
    Some(values)
}

/// True when the cell at `(row, col)` should show an outgoing FK jump arrow.
pub fn cell_can_jump(desc: Option<&DbTableDescription>, row: &DbRow, col: usize, columns: &[DbResultColumn]) -> bool {
    let Some(desc) = desc else { return false };
    let Some(col_name) = columns.get(col).map(|c| c.name.as_str()) else { return false };
    desc.foreign_keys.iter().any(|fk| fk.outgoing && fk.columns.iter().any(|c| c.name == col_name) && fk_values(fk, row, columns).is_some())
}

/// Builds a `DbFkJump` payload for the first eligible outgoing FK attached to `col` in `row` (never builds SQL).
pub fn build_fk_jump(desc: &DbTableDescription, row: &DbRow, col: usize, columns: &[DbResultColumn]) -> Option<(DbForeignKey, DbFkJump)> {
    let col_name = columns.get(col)?.name.as_str();
    let (fk, values) =
        desc.foreign_keys.iter().filter(|fk| fk.outgoing && fk.columns.iter().any(|c| c.name == col_name)).find_map(|fk| {
            let values = fk_values(fk, row, columns)?.into_iter().cloned().collect();
            Some((fk, values))
        })?;
    let jump =
        DbFkJump { source_schema: desc.schema.name.clone(), source_table: desc.name.name.clone(), foreign_key: fk.name.clone(), values };
    Some((fk.clone(), jump))
}

/// Formats a row count with comma separators (`12,345`).
pub fn format_count(n: i64) -> String {
    let negative = n < 0;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + usize::from(negative));
    if negative {
        out.push('-');
    }
    for (at, ch) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Maps a result column position to its index in `DescribeTable.columns`.
pub fn describe_column_index(desc: Option<&DbTableDescription>, result_col: &DbResultColumn) -> Option<u32> {
    let desc = desc?;
    let name = if !result_col.source_column.is_empty() { result_col.source_column.as_str() } else { result_col.name.as_str() };
    desc.columns.iter().position(|c| c.name.name == name).map(|idx| idx as u32)
}

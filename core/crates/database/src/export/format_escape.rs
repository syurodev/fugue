//! Escaping, quoting, decimal detection, and formula neutralization helpers for exports.

use std::borrow::Cow;

use crate::pg::value::{DbValue, DbValueKind};

const SQL_NULL: &str = "NULL";
const FORMULA_START: &[u8] = b"=+-@\t\r";

/// Returns `true` when `text` is a plain decimal number: optional sign, digits with at most one
/// decimal point, and an optional exponent. Rejects `NaN`, `Infinity`, hex literals, underscores, etc.
pub(crate) fn is_decimal(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = skip_sign(bytes, 0);
    let (mut digits, next) = scan_digits(bytes, i);
    i = next;
    if bytes.get(i) == Some(&b'.') {
        let (frac, next_frac) = scan_digits(bytes, i + 1);
        digits += frac;
        i = next_frac;
    }
    if digits == 0 {
        return false;
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let (exp, next_exp) = scan_digits(bytes, skip_sign(bytes, i + 1));
        if exp == 0 {
            return false;
        }
        i = next_exp;
    }
    i == bytes.len()
}

fn skip_sign(bytes: &[u8], i: usize) -> usize {
    if matches!(bytes.get(i), Some(b'+' | b'-')) {
        i + 1
    } else {
        i
    }
}

fn scan_digits(bytes: &[u8], start: usize) -> (usize, usize) {
    let mut end = start;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
    }
    (end - start, end)
}

fn is_numeric(kind: DbValueKind) -> bool {
    matches!(kind, DbValueKind::Int | DbValueKind::BigInt | DbValueKind::Decimal | DbValueKind::Float)
}

/// Prefixes a spreadsheet formula trigger with `'` unless the cell is a plain decimal number.
pub(crate) fn neutralize(kind: DbValueKind, text: &str) -> Cow<'_, str> {
    let Some(&first) = text.as_bytes().first() else {
        return Cow::Borrowed(text);
    };
    if !FORMULA_START.contains(&first) || (is_numeric(kind) && is_decimal(text)) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 1);
    out.push('\'');
    out.push_str(text);
    Cow::Owned(out)
}

pub(super) fn cell_text(v: &DbValue) -> Cow<'_, str> {
    match v.kind {
        DbValueKind::Null => Cow::Borrowed(""),
        DbValueKind::Bool => Cow::Borrowed(if v.bool_value { "true" } else { "false" }),
        DbValueKind::Int => Cow::Owned(v.int_value.to_string()),
        _ => Cow::Borrowed(&v.text),
    }
}

fn csv_needs_quotes(field: &str) -> bool {
    if field.is_empty() {
        return false;
    }
    if field == "\\." {
        return true;
    }
    if field.bytes().any(|b| matches!(b, b',' | b'"' | b'\r' | b'\n')) {
        return true;
    }
    // Matches Go's encoding/csv fieldNeedsQuotes: quote when the first rune is whitespace.
    field.chars().next().is_some_and(char::is_whitespace)
}

pub(super) fn push_csv_field(out: &mut String, field: &str) {
    if !csv_needs_quotes(field) {
        out.push_str(field);
        return;
    }
    out.push('"');
    for ch in field.chars() {
        if ch == '"' {
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
}

pub(super) fn push_tsv_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
}

pub(super) fn push_md_escaped(out: &mut String, text: &str) {
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '|' => out.push_str("\\|"),
            '<' => out.push_str("&lt;"),
            '&' => out.push_str("&amp;"),
            '[' => out.push_str("\\["),
            ']' => out.push_str("\\]"),
            '!' => out.push_str("\\!"),
            '`' => out.push_str("\\`"),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                out.push_str("<br>");
            }
            '\n' => out.push_str("<br>"),
            other => out.push(other),
        }
    }
}

fn quote_pg_string(out: &mut String, text: &str) {
    let has_backslash = text.contains('\\');
    if has_backslash {
        out.push('E');
    }
    out.push('\'');
    for ch in text.chars() {
        match ch {
            '\'' => out.push_str("''"),
            '\\' if has_backslash => out.push_str("\\\\"),
            other => out.push(other),
        }
    }
    out.push('\'');
}

pub(super) fn push_sql_literal(out: &mut String, v: &DbValue) {
    match v.kind {
        DbValueKind::Null => out.push_str(SQL_NULL),
        DbValueKind::Bool => out.push_str(if v.bool_value { "TRUE" } else { "FALSE" }),
        DbValueKind::Int => out.push_str(&v.int_value.to_string()),
        DbValueKind::Binary => {
            out.push_str("decode('");
            out.push_str(&v.text);
            out.push_str("', 'hex')");
        }
        kind if is_numeric(kind) && is_decimal(&v.text) => out.push_str(&v.text),
        _ => quote_pg_string(out, &v.text),
    }
}

//! Typed cell values and result column metadata (DB-14, matching Go's `pgValue`).
//! `Debug` implementations omit server text and column names (Rule 9).

use std::fmt;

/// Maximum text bytes returned for a single cell in a page (64 KiB).
pub const MAX_CELL_BYTES: usize = 64 * 1024;
/// Maximum decoded bytes shown as lowercase hex for a binary cell.
pub const BINARY_PREVIEW_BYTES: usize = 64;
/// Largest integer represented exactly by a JavaScript number (`2^53`).
const MAX_SAFE_INT: i64 = 1i64 << 53;

/// Type tag for a cell value (mirrors `fugue.database.v1.DbValueKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DbValueKind {
    Null,
    Bool,
    Int,
    BigInt,
    Decimal,
    Float,
    Text,
    Binary,
    Date,
    Time,
    Timestamp,
    Json,
    Other,
}

/// One typed cell. Its `Debug` never prints `text` (which comes from an untrusted server).
#[derive(Clone, PartialEq, Eq)]
pub struct DbValue {
    pub kind: DbValueKind,
    pub bool_value: bool,
    pub int_value: i64,
    pub text: String,
    pub length: i64,
    pub truncated: bool,
}

impl fmt::Debug for DbValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DbValue")
            .field("kind", &self.kind)
            .field("bool_value", &self.bool_value)
            .field("int_value", &self.int_value)
            .field("length", &self.length)
            .field("truncated", &self.truncated)
            .finish_non_exhaustive()
    }
}

impl DbValue {
    pub(crate) fn null() -> Self {
        Self { kind: DbValueKind::Null, bool_value: false, int_value: 0, text: String::new(), length: 0, truncated: false }
    }

    pub(crate) fn bool(val: bool) -> Self {
        Self { kind: DbValueKind::Bool, bool_value: val, int_value: 0, text: String::new(), length: 0, truncated: false }
    }

    pub(crate) fn int(val: i64) -> Self {
        Self { kind: DbValueKind::Int, bool_value: false, int_value: val, text: String::new(), length: 0, truncated: false }
    }

    pub(crate) fn binary(decoded_preview: &[u8], decoded_len: usize) -> Self {
        let truncated = decoded_len > BINARY_PREVIEW_BYTES;
        let text = hex_encode(decoded_preview);
        let length = i64::try_from(decoded_len).unwrap_or(i64::MAX);
        Self { kind: DbValueKind::Binary, bool_value: false, int_value: 0, text, length, truncated }
    }

    /// Estimated wire size in bytes used for page and response budget accounting.
    pub(crate) fn est_bytes(&self) -> usize {
        self.text.len() + 24
    }
}

/// One ancestor relation of a result column (by partition or inheritance).
/// `Debug` omits server-supplied names.
#[derive(Clone, PartialEq, Eq)]
pub struct SourceTable {
    pub schema: String,
    pub table: String,
}

impl fmt::Debug for SourceTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourceTable").field("schema_len", &self.schema.len()).field("table_len", &self.table.len()).finish()
    }
}

/// Column metadata of a result set. `Debug` omits server-supplied names (Rule 9).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ResultColumn {
    pub name: String,
    pub type_name: String,
    pub nullable: Option<bool>,
    pub source_schema: String,
    pub source_table: String,
    pub source_column: String,
    pub source_relkind: String,
    pub source_ancestors: Vec<SourceTable>,
    /// True when the column had a table OID but the source lookup failed or timed out.
    pub source_lookup_failed: bool,
}

impl ResultColumn {
    pub(crate) fn basic(name: String, type_name: String) -> Self {
        Self { name, type_name, ..Self::default() }
    }

    pub(crate) fn est_bytes(&self) -> usize {
        let anc: usize = self.source_ancestors.iter().map(|a| a.schema.len() + a.table.len() + 8).sum();
        self.name.len() + self.type_name.len() + self.source_schema.len() + self.source_table.len() + self.source_column.len() + anc + 24
    }
}

impl fmt::Debug for ResultColumn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResultColumn")
            .field("name_len", &self.name.len())
            .field("type_name_len", &self.type_name.len())
            .field("nullable", &self.nullable)
            .field("ancestors_len", &self.source_ancestors.len())
            .field("source_lookup_failed", &self.source_lookup_failed)
            .finish_non_exhaustive()
    }
}

pub(crate) fn is_utf8_char_start(b: u8) -> bool {
    (b & 0xC0) != 0x80
}

fn clamp_utf8_boundary(bytes: &[u8], limit: usize) -> usize {
    let mut cut = limit.min(bytes.len());
    while cut > 0 && !is_utf8_char_start(bytes[cut]) {
        cut -= 1;
    }
    cut
}

fn clamp_str_boundary(s: &str, limit: usize) -> &str {
    if s.len() <= limit {
        return s;
    }
    let mut cut = limit;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    &s[..cut]
}

/// Builds a text-like `DbValue` from the buffered prefix of a cell and its full wire byte length.
pub(crate) fn text_value(kind: DbValueKind, prefix: &[u8], full_len: usize) -> DbValue {
    let length = i64::try_from(full_len).unwrap_or(i64::MAX);
    if full_len <= MAX_CELL_BYTES && prefix.len() == full_len {
        let lossy = String::from_utf8_lossy(prefix);
        let truncated = lossy.len() > MAX_CELL_BYTES;
        let text = if truncated { clamp_str_boundary(&lossy, MAX_CELL_BYTES).to_owned() } else { lossy.into_owned() };
        return DbValue { kind, bool_value: false, int_value: 0, text, length, truncated };
    }
    let cut = if prefix.len() > MAX_CELL_BYTES {
        clamp_utf8_boundary(prefix, MAX_CELL_BYTES)
    } else if full_len > prefix.len() {
        clamp_utf8_boundary(prefix, prefix.len())
    } else {
        prefix.len()
    };
    let lossy = String::from_utf8_lossy(&prefix[..cut]);
    let text = clamp_str_boundary(&lossy, MAX_CELL_BYTES).to_owned();
    DbValue { kind, bool_value: false, int_value: 0, text, length, truncated: true }
}

fn bool_value(prefix: &[u8], full_len: usize) -> DbValue {
    if full_len == prefix.len() {
        match prefix {
            b"t" | b"true" | b"1" => return DbValue::bool(true),
            b"f" | b"false" | b"0" => return DbValue::bool(false),
            _ => {}
        }
    }
    text_value(DbValueKind::Other, prefix, full_len)
}

fn int_value(prefix: &[u8], full_len: usize) -> DbValue {
    if full_len == prefix.len() {
        if let Ok(s) = std::str::from_utf8(prefix) {
            if let Ok(n) = s.parse::<i64>() {
                if (-MAX_SAFE_INT..=MAX_SAFE_INT).contains(&n) {
                    return DbValue::int(n);
                }
                return DbValue {
                    kind: DbValueKind::BigInt,
                    bool_value: false,
                    int_value: 0,
                    text: n.to_string(),
                    length: 0,
                    truncated: false,
                };
            }
        }
    }
    text_value(DbValueKind::BigInt, prefix, full_len)
}

/// Encodes one non-null, non-bytea cell from its PostgreSQL OID, buffered prefix, and full length.
pub(crate) fn encode_cell(oid: u32, prefix: &[u8], full_len: usize) -> DbValue {
    match oid {
        16 => bool_value(prefix, full_len),
        20 | 21 | 23 | 26 | 28 => int_value(prefix, full_len),
        1700 => text_value(DbValueKind::Decimal, prefix, full_len),
        700 | 701 => text_value(DbValueKind::Float, prefix, full_len),
        1082 => text_value(DbValueKind::Date, prefix, full_len),
        1083 | 1266 => text_value(DbValueKind::Time, prefix, full_len),
        1114 | 1184 => text_value(DbValueKind::Timestamp, prefix, full_len),
        114 | 3802 => text_value(DbValueKind::Json, prefix, full_len),
        19 | 25 | 1042 | 1043 => text_value(DbValueKind::Text, prefix, full_len),
        _ => text_value(DbValueKind::Other, prefix, full_len),
    }
}

pub(crate) fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

//! Layer 6 masking for agent database reads: host secret mask, `fugue-secrets` scanner,
//! credential-hash shapes, mask-before-cut cells, and fail-closed sensitive-column masking
//! across the source table, all ancestors, and all descendants.

use std::sync::Arc;

use super::sources::AgentColumnSource;
use crate::catalog::text::{column_sensitive, display_name};
use crate::model::Connection;
use crate::pg::value::{DbValue, DbValueKind};

/// Host-supplied masker covering stored and in-memory secrets.
pub type AgentTextMask = Arc<dyn Fn(&str) -> String + Send + Sync>;

const HASH_PLACEHOLDER: &str = "[secret:credential-hash]";

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn has_hex_run(bytes: &[u8], start: usize, len: usize) -> bool {
    if start + len > bytes.len() {
        return false;
    }
    bytes[start..start + len].iter().all(u8::is_ascii_hexdigit) && (start + len == bytes.len() || !is_word_byte(bytes[start + len]))
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn match_ci_word(bytes: &[u8], i: usize, word: &[u8]) -> Option<usize> {
    let end = i + word.len();
    if end > bytes.len() || !bytes[i..end].eq_ignore_ascii_case(word) {
        return None;
    }
    if end < bytes.len() && is_word_byte(bytes[end]) {
        return None;
    }
    Some(end)
}

fn match_token_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'\'' && bytes[i] != b'"' {
        i += 1;
    }
    i
}

fn match_identified_clause(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = match_ci_word(bytes, start, b"IDENTIFIED")?;
    i = skip_ws(bytes, i);
    if i == start + "IDENTIFIED".len() {
        return None;
    }
    if let Some(after_with) = match_ci_word(bytes, i, b"WITH") {
        let mut j = skip_ws(bytes, after_with);
        if j == after_with {
            return None;
        }
        let wstart = j;
        while j < bytes.len() && is_word_byte(bytes[j]) {
            j += 1;
        }
        if j == wstart {
            return None;
        }
        i = skip_ws(bytes, j);
    }
    let after_kw = match_ci_word(bytes, i, b"BY")
        .or_else(|| match_ci_word(bytes, i, b"AS"))
        .or_else(|| match_ci_word(bytes, i, b"VIA"))
        .or_else(|| match_ci_word(bytes, i, b"USING"))?;
    i = skip_ws(bytes, after_kw);
    if i == after_kw {
        return None;
    }
    if let Some(after_pw) = match_ci_word(bytes, i, b"PASSWORD") {
        let j = skip_ws(bytes, after_pw);
        if j > after_pw {
            i = j;
        }
    }
    if bytes.get(i) != Some(&b'\'') {
        return None;
    }
    i += 1;
    while i < bytes.len() && bytes[i] != b'\'' {
        i += 1;
    }
    if bytes.get(i) != Some(&b'\'') {
        return None;
    }
    Some(i + 1)
}

fn match_hash_at(bytes: &[u8], i: usize) -> Option<usize> {
    let prev_word = i > 0 && is_word_byte(bytes[i - 1]);
    let b = bytes[i];
    if b == b'*' && has_hex_run(bytes, i + 1, 40) {
        return Some(i + 41);
    }
    if !prev_word
        && (b == b'm' || b == b'M')
        && bytes.get(i..i + 3).is_some_and(|p| p.eq_ignore_ascii_case(b"md5"))
        && has_hex_run(bytes, i + 3, 32)
    {
        return Some(i + 35);
    }
    if bytes.get(i..).is_some_and(|rest| rest.starts_with(b"SCRAM-SHA-256$")) {
        let end = match_token_end(bytes, i + "SCRAM-SHA-256$".len());
        if end > i + "SCRAM-SHA-256$".len() {
            return Some(end);
        }
    }
    if bytes.get(i..i + 3) == Some(b"$A$")
        && bytes.get(i + 3..i + 6).is_some_and(|d| d.iter().all(u8::is_ascii_digit))
        && bytes.get(i + 6) == Some(&b'$')
    {
        let end = match_token_end(bytes, i + 7);
        if end > i + 7 {
            return Some(end);
        }
    }
    if !prev_word && (b == b'i' || b == b'I') {
        return match_identified_clause(bytes, i);
    }
    None
}

/// Masks MySQL `*<40 hex>`, PostgreSQL `md5<32 hex>`, `SCRAM-SHA-256$...`, `$A$<ddd>$...`, and
/// `IDENTIFIED [WITH <plugin>] (BY|AS|VIA|USING) [PASSWORD] '...'`.
pub(crate) fn mask_credential_hashes(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::new();
    let mut last = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(end) = match_hash_at(bytes, i) {
            if out.is_empty() {
                out.reserve(text.len());
            }
            out.push_str(&text[last..i]);
            out.push_str(HASH_PLACEHOLDER);
            last = end;
            i = end;
        } else {
            i += 1;
        }
    }
    if out.is_empty() {
        return text.to_owned();
    }
    out.push_str(&text[last..]);
    out
}

/// Applies the host secret mask, `fugue-secrets` scanner, and credential-hash masking.
pub(crate) fn mask_text(text: &str, host_mask: Option<&AgentTextMask>) -> String {
    if text.is_empty() {
        return String::new();
    }
    let step1 = match host_mask {
        Some(m) => m(text),
        None => text.to_owned(),
    };
    let findings = fugue_secrets::find(&step1);
    let step2 = if findings.is_empty() { step1 } else { fugue_secrets::mask(&step1, &findings) };
    mask_credential_hashes(&step2)
}

fn cut_utf8(s: &str, limit: usize) -> (&str, bool) {
    if s.len() <= limit {
        return (s, false);
    }
    let mut cut = limit;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    (&s[..cut], true)
}

/// Masks `raw_text` first and then cuts to `cell_limit` bytes so a secret crossing the cell
/// boundary is never shown in part.
pub(crate) fn cut_masked_cell(raw_text: &str, raw_truncated: bool, cell_limit: usize, host_mask: Option<&AgentTextMask>) -> (String, bool) {
    let masked = mask_text(raw_text, host_mask);
    let (cut, was_cut) = cut_utf8(&masked, cell_limit);
    (cut.to_owned(), raw_truncated || was_cut)
}

pub(crate) fn redacted_column(name: &str) -> String {
    format!("«redacted:{}»", display_name(name))
}

fn is_user_schema(schema: &str) -> bool {
    !schema.is_empty() && schema != "pg_catalog" && schema != "information_schema" && !schema.starts_with("pg_")
}

/// Returns per-column masking decisions. When the connection has no sensitive pattern, nothing is
/// masked. With any pattern, `EXPLAIN` is masked whole, and every query column is masked unless
/// its source lookup succeeded, its relkind is `r` or `p` in a user schema, and no pattern matches
/// the source table, any ancestor, or any descendant.
pub(crate) fn sensitive_mask(conn: &Connection, sources: &[AgentColumnSource], explain: bool) -> Vec<bool> {
    let patterns = &conn.settings.sensitive_columns;
    if patterns.is_empty() {
        return vec![false; sources.len()];
    }
    if explain {
        return vec![true; sources.len()];
    }
    sources
        .iter()
        .map(|src| {
            if src.failed || src.column.is_empty() || (src.relkind != "r" && src.relkind != "p") || !is_user_schema(&src.schema) {
                return true;
            }
            if column_sensitive(patterns, false, &src.schema, &src.table, &src.column) {
                return true;
            }
            for t in src.ancestors.iter().chain(&src.descendants) {
                if column_sensitive(patterns, false, &t.schema, &t.table, &src.column) {
                    return true;
                }
            }
            false
        })
        .collect()
}

pub(crate) fn cell_raw_text(v: &DbValue) -> String {
    match v.kind {
        DbValueKind::Bool => v.bool_value.to_string(),
        DbValueKind::Int => v.int_value.to_string(),
        DbValueKind::Binary => {
            let mut s = format!("0x{}", v.text);
            if v.length > i64::try_from(v.text.len() / 2).unwrap_or(i64::MAX) {
                s.push_str(&format!("…({} bytes)", v.length));
            }
            s
        }
        _ => v.text.clone(),
    }
}

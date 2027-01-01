//! Untrusted server identifier escaping, text sanitization, glob filtering, and sensitive matching.

use std::fmt::Write as _;

use fugue_platform::errcode::{Code, Error};
use unicode_general_category::{get_general_category, GeneralCategory};

use super::model::{Ident, MAX_CATALOG_NAME_BYTES};

/// Reports whether `c` can alter layout or hide meaning (control, bidi/format, line/paragraph
/// separators, or the Unicode replacement character).
pub(crate) fn hidden(c: char) -> bool {
    c.is_control()
        || get_general_category(c) == GeneralCategory::Format
        || c == '\u{2028}'
        || c == '\u{2029}'
        || c == char::REPLACEMENT_CHARACTER
}

/// Converts an identifier into display text: `\` becomes `\\`, hidden characters become visible
/// `\u{XXXX}` escapes, and output is cut at [`MAX_CATALOG_NAME_BYTES`] on whole escapes.
pub(crate) fn display_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len().min(MAX_CATALOG_NAME_BYTES));
    let mut piece = String::with_capacity(12);
    for c in name.chars() {
        piece.clear();
        if c == '\\' {
            piece.push_str(r"\\");
        } else if hidden(c) {
            let _ = write!(piece, "\\u{{{:04X}}}", u32::from(c));
        } else {
            piece.push(c);
        }
        if out.len() + piece.len() > MAX_CATALOG_NAME_BYTES {
            break;
        }
        out.push_str(&piece);
    }
    out
}

/// Validates a raw server identifier that must be kept exactly so callers can send it back.
pub(crate) fn catalog_ident(raw: &[u8]) -> Option<Ident> {
    if raw.is_empty() || raw.len() > MAX_CATALOG_NAME_BYTES || raw.contains(&0) {
        return None;
    }
    let name = std::str::from_utf8(raw).ok()?;
    Some(Ident { name: name.to_owned(), display: display_name(name) })
}

/// Repairs a raw identifier that only references an object or column elsewhere.
pub(crate) fn repair_ident(raw: &[u8]) -> Ident {
    if let Some(id) = catalog_ident(raw) {
        return id;
    }
    let lossy = String::from_utf8_lossy(raw);
    let no_nul: String = lossy.chars().filter(|&c| c != '\0').collect();
    let name = cut_str_bytes(&no_nul, MAX_CATALOG_NAME_BYTES).to_owned();
    let display = display_name(&name);
    Ident { name, display }
}

/// Cleans free text (comment, default, type, definition): drops invalid UTF-8 and hidden chars
/// except `\n` and `\t`, cuts at `limit` bytes, and reports whether `raw` exceeded `limit`.
pub(crate) fn catalog_text(raw: &[u8], limit: usize) -> (String, bool) {
    let was_long = raw.len() > limit;
    let valid_input = std::str::from_utf8(raw).ok();
    let lossy = String::from_utf8_lossy(raw);
    let mut out = String::with_capacity(lossy.len().min(limit));
    for c in lossy.chars() {
        if c == char::REPLACEMENT_CHARACTER && valid_input.is_none_or(|s| !s.contains('\u{FFFD}')) {
            continue;
        }
        if c != '\n' && c != '\t' && hidden(c) {
            continue;
        }
        if out.len() + c.len_utf8() > limit {
            return (out, true);
        }
        out.push(c);
    }
    (out, was_long)
}

fn cut_str_bytes(s: &str, limit: usize) -> &str {
    if s.len() <= limit {
        return s;
    }
    let mut cut = limit;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    &s[..cut]
}

/// Validates caller-supplied schema or object names before binding them as query parameters.
pub(crate) fn check_names(names: &[&str]) -> Result<(), Error> {
    for &n in names {
        if n.is_empty() || n.len() > MAX_CATALOG_NAME_BYTES || n.contains('\0') {
            return Err(Error::new(Code::InvalidArgument, "a schema or object name is empty, too long or not valid text"));
        }
    }
    Ok(())
}

/// Matches `name` against `pattern` where `*` matches any run of characters (including none).
pub(crate) fn glob_match(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == name;
    }
    let Some(mut rest) = name.strip_prefix(parts[0]) else { return false };
    for mid in &parts[1..parts.len() - 1] {
        let Some(pos) = rest.find(mid) else { return false };
        rest = &rest[pos + mid.len()..];
    }
    rest.ends_with(parts[parts.len() - 1])
}

/// Applies the connection's schema filter (exact port of Go's `schemaAllowed`).
pub(crate) fn schema_allowed(filter: &[String], database: &str, schema: &str) -> bool {
    if filter.is_empty() {
        return true;
    }
    let qualified = format!("{database}.{schema}");
    filter.iter().any(|entry| {
        if entry.contains('.') && (glob_match(entry, &qualified) || entry == schema) {
            return true;
        }
        glob_match(entry, schema)
    })
}

/// Matches a `schema.table.column` sensitive pattern (exact port of Go's `columnSensitive`).
pub(crate) fn column_sensitive(patterns: &[String], fold: bool, schema: &str, table: &str, column: &str) -> bool {
    patterns.iter().any(|pat| {
        let mut segs = pat.split('.');
        let (Some(s), Some(t), Some(c), None) = (segs.next(), segs.next(), segs.next(), segs.next()) else {
            return false;
        };
        seg_match(s, schema, fold) && seg_match(t, table, fold) && seg_match(c, column, fold)
    })
}

fn seg_match(pattern: &str, name: &str, fold: bool) -> bool {
    if fold {
        glob_match(&pattern.to_lowercase(), &name.to_lowercase())
    } else {
        glob_match(pattern, name)
    }
}

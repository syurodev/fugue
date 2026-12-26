//! The JSON the Go host writes for a sealed snapshot payload and a list cursor, byte for byte.

use std::fmt::Write as _;

use crate::records::Snapshot;

/// A JSON string with Go's default escapes, which include `<`, `>`, `&`, U+2028 and U+2029.
fn string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' | '\0'..='\x1f' => {
                // Writing to a string cannot fail.
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `{"title":…,"assignee":…,"fields":{…}}` without an empty assignee or field map.
pub(crate) fn payload(snapshot: &Snapshot) -> String {
    let mut out = String::from("{\"title\":");
    string(&mut out, &snapshot.title);
    if !snapshot.assignee.is_empty() {
        out.push_str(",\"assignee\":");
        string(&mut out, &snapshot.assignee);
    }
    if !snapshot.fields.is_empty() {
        out.push_str(",\"fields\":{");
        for (at, (name, value)) in snapshot.fields.iter().enumerate() {
            if at > 0 {
                out.push(',');
            }
            string(&mut out, name);
            out.push(':');
            string(&mut out, value);
        }
        out.push('}');
    }
    out.push('}');
    out
}

/// `{"u":…,"i":…}`, the place after which the next page starts.
pub(crate) fn cursor(updated_at_ms: i64, item_id: &str) -> String {
    let mut out = format!("{{\"u\":{updated_at_ms},\"i\":");
    string(&mut out, item_id);
    out.push('}');
    out
}

//! The JSON columns of an entry, byte for byte as Go's `encoding/json` writes them: the full-text
//! index is built from `keywords_json`, so another escaping would index other words.

use std::fmt::Write as _;

use serde::Deserialize;

use crate::entry::{Anchor, Provenance};
use crate::error::{internal, Failure};

/// A JSON string with Go's default escapes, which include `<`, `>`, `&`, U+2028 and U+2029.
pub(crate) fn string(out: &mut String, text: &str) {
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

fn list<T>(items: &[T], mut each: impl FnMut(&mut String, &T)) -> String {
    let mut out = String::from("[");
    for (at, item) in items.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        each(&mut out, item);
    }
    out.push(']');
    out
}

pub(crate) fn keywords(words: &[String]) -> String {
    list(words, |out, word| string(out, word))
}

pub(crate) fn anchors(anchors: &[Anchor]) -> String {
    list(anchors, |out, anchor| {
        out.push_str("{\"root_name\":");
        string(out, &anchor.root_name);
        out.push_str(",\"rel_path\":");
        string(out, &anchor.rel_path);
        out.push_str(",\"content_hash\":");
        string(out, &anchor.content_hash);
        out.push('}');
    })
}

pub(crate) fn provenance(value: &Provenance) -> String {
    let fields = [
        ("principal", &value.principal),
        ("session_id", &value.session_id),
        ("role", &value.role),
        ("run_id", &value.run_id),
        ("import_file", &value.import_file),
    ];
    let mut out = String::from("{");
    for (name, text) in fields {
        if text.is_empty() {
            continue;
        }
        if out.len() > 1 {
            out.push(',');
        }
        string(&mut out, name);
        out.push(':');
        string(&mut out, text);
    }
    out.push('}');
    out
}

#[derive(Deserialize)]
struct StoredAnchor {
    #[serde(default)]
    root_name: String,
    #[serde(default)]
    rel_path: String,
    #[serde(default)]
    content_hash: String,
}

/// The three JSON columns of a row. The parse error is dropped: it may quote the column.
pub(crate) fn decode(keywords: &str, anchors: &str, provenance: &str) -> Result<(Vec<String>, Vec<Anchor>, Provenance), Failure> {
    let words: Option<Vec<String>> = serde_json::from_str(keywords).map_err(|_| internal("decode memory keywords"))?;
    let stored: Option<Vec<StoredAnchor>> = serde_json::from_str(anchors).map_err(|_| internal("decode memory anchors"))?;
    let provenance: Option<Provenance> = serde_json::from_str(provenance).map_err(|_| internal("decode memory provenance"))?;
    let anchors = stored
        .unwrap_or_default()
        .into_iter()
        .map(|a| Anchor { root_name: a.root_name, rel_path: a.rel_path, content_hash: a.content_hash })
        .collect();
    Ok((words.unwrap_or_default(), anchors, provenance.unwrap_or_default()))
}

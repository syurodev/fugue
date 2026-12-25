//! Writing JSON as the Go host writes it, and re-indenting a valid text under a byte budget.

use std::collections::BTreeMap;
use std::fmt::Write;

use super::{Type, Value};

/// How deep a value is written; what nests deeper was never read as structure.
const MAX_WRITE_DEPTH: usize = 64;

/// `text` as a string literal, escaped as Go's `json.Marshal` does.
pub(crate) fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    push_quoted(&mut out, text);
    out
}

fn push_quoted(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' | '\0'..='\u{1f}' => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            _ => out.push(c),
        }
    }
    out.push('"');
}

/// A value as compact JSON: keys sorted by their bytes, a repeated key keeping its last value, and
/// numbers as written.
pub(crate) fn compact(value: Value<'_>) -> String {
    let mut out = String::new();
    push_value(&mut out, value, 0);
    out
}

fn push_value(out: &mut String, value: Value<'_>, depth: usize) {
    match value.kind() {
        Type::String => push_quoted(out, &value.string().unwrap_or_default()),
        Type::Array if depth < MAX_WRITE_DEPTH => {
            out.push('[');
            for (i, element) in value.elements().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                push_value(out, element, depth + 1);
            }
            out.push(']');
        }
        Type::Object if depth < MAX_WRITE_DEPTH => {
            let members: BTreeMap<_, _> = value.members().collect();
            out.push('{');
            for (i, (key, member)) in members.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                push_quoted(out, key);
                out.push(':');
                push_value(out, *member, depth + 1);
            }
            out.push('}');
        }
        _ => out.push_str(value.raw()),
    }
}

/// A valid value without the space between its parts, everything else as written.
pub(crate) fn strip_space(value: Value<'_>) -> String {
    let mut out = String::with_capacity(value.raw().len());
    let (mut in_string, mut escaped) = (false, false);
    for c in value.raw().chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if matches!(c, ' ' | '\t' | '\n' | '\r') {
            continue;
        } else if c == '"' {
            in_string = true;
        }
        out.push(c);
    }
    out
}

/// Whether no value of the text nests deeper than `limit`. Brackets inside a string do not count.
pub(crate) fn depth_within(text: &str, limit: usize) -> bool {
    let mut depth = 0i64;
    let (mut in_string, mut escaped) = (false, false);
    for byte in text.bytes() {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                if usize::try_from(depth).is_ok_and(|depth| depth > limit) {
                    return false;
                }
            }
            b'}' | b']' => depth -= 1,
            _ => {}
        }
    }
    true
}

fn newline(out: &mut String, depth: usize) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// A valid JSON text with two-space indents, empty objects and arrays on one line; `None`, with no
/// more written, when the result would pass `limit` bytes.
pub(crate) fn indent(text: &str, limit: usize) -> Option<String> {
    let mut out = String::new();
    let mut depth = 0usize;
    let (mut in_string, mut escaped) = (false, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if out.len() > limit {
            return None;
        }
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            ' ' | '\t' | '\n' | '\r' => {}
            '{' | '[' => {
                out.push(c);
                while chars.next_if(|&next| matches!(next, ' ' | '\t' | '\n' | '\r')).is_some() {}
                if let Some(close) = chars.next_if(|&next| next == '}' || next == ']') {
                    out.push(close);
                } else {
                    depth += 1;
                    newline(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            _ => out.push(c),
        }
    }
    (out.len() <= limit).then_some(out)
}

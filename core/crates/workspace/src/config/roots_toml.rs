//! Rewrites the `[[roots]]` tables of `fugue.toml`, keeping every other byte.

use toml::{Table, Value};

use super::table::invalid;
use crate::{Result, Root};

/// Where the scan is inside a value that spans lines.
#[derive(Default)]
struct Scan {
    multi: Option<u8>,
    depth: usize,
}

impl Scan {
    fn top_level(&self) -> bool {
        self.multi.is_none() && self.depth == 0
    }

    /// Reads a line and says whether it belongs to a value or a key.
    fn line(&mut self, line: &[u8]) -> bool {
        let continued = !self.top_level();
        let mut token = false;
        let mut i = 0;
        while i < line.len() {
            if let Some(quote) = self.multi {
                if quote == b'"' && line[i] == b'\\' {
                    i += 2;
                } else if line[i..].starts_with(&[quote; 3]) {
                    i += 3;
                    let extra = line[i..].iter().take(2).take_while(|b| **b == quote).count();
                    i += extra;
                    self.multi = None;
                } else {
                    i += 1;
                }
                continue;
            }
            match line[i] {
                b' ' | b'\t' => i += 1,
                b'#' => break,
                quote @ (b'"' | b'\'') => {
                    token = true;
                    if line[i..].starts_with(&[quote; 3]) {
                        self.multi = Some(quote);
                        i += 3;
                    } else {
                        i += 1;
                        while i < line.len() && line[i] != quote {
                            i += if quote == b'"' && line[i] == b'\\' { 2 } else { 1 };
                        }
                        i += 1;
                    }
                }
                other => {
                    token = true;
                    match other {
                        b'[' | b'{' => self.depth += 1,
                        b']' | b'}' => self.depth = self.depth.saturating_sub(1),
                        _ => {}
                    }
                    i += 1;
                }
            }
        }
        continued || token
    }
}

/// `Some(true)` for a `[[roots]]` header, `Some(false)` for any other header.
fn header(line: &str) -> Option<bool> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    if !trimmed.starts_with('[') {
        return None;
    }
    let Some(rest) = trimmed.strip_prefix("[[") else {
        return Some(false);
    };
    let Some((name, after)) = rest.split_once("]]") else {
        return Some(false);
    };
    let after = after.trim_start_matches([' ', '\t']);
    if !after.is_empty() && !after.starts_with('#') {
        return None;
    }
    let name = name.trim_matches([' ', '\t']);
    let name = ['"', '\''].iter().find_map(|q| name.strip_prefix(*q).and_then(|n| n.strip_suffix(*q))).unwrap_or(name);
    Some(name == "roots")
}

fn trim_ending(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

/// The byte ranges of the `[[roots]]` tables.
fn spans(text: &str) -> Vec<(usize, usize)> {
    let mut scan = Scan::default();
    let mut out = Vec::new();
    let mut open: Option<(usize, usize)> = None;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let (start, end) = (at, at + line.len());
        at = end;
        let body = trim_ending(line);
        if scan.top_level() {
            if let Some(is_roots) = header(body) {
                out.extend(open.take());
                open = is_roots.then_some((start, end));
                continue;
            }
        }
        if scan.line(body.as_bytes()) {
            if let Some(span) = &mut open {
                span.1 = end;
            }
        }
    }
    out.extend(open);
    out
}

fn blank_prefix(text: &str) -> usize {
    ["\r\n", "\n"].iter().find(|p| text.starts_with(**p)).map_or(0, |p| p.len())
}

fn splice(text: &str, spans: &[(usize, usize)], block: &str, newline: &str) -> String {
    let mut out = String::new();
    if spans.is_empty() {
        out.push_str(text);
        if !block.is_empty() && !text.is_empty() && !text.ends_with("\n\n") && !text.ends_with("\r\n\r\n") {
            out.push_str(newline);
            if !text.ends_with('\n') {
                out.push_str(newline);
            }
        }
        out.push_str(block);
        return out;
    }
    let mut cursor = 0;
    for (i, &(start, end)) in spans.iter().enumerate() {
        out.push_str(&text[cursor..start]);
        cursor = end;
        if i == 0 && !block.is_empty() {
            out.push_str(block);
            let apart = spans.get(1).is_none_or(|next| cursor < next.0);
            let rest = &text[cursor..];
            if apart
                && !rest.is_empty()
                && blank_prefix(rest) == 0
                && header(trim_ending(rest.split('\n').next().unwrap_or(rest))).is_some()
            {
                out.push_str(newline);
            }
            continue;
        }
        let blank = blank_prefix(&text[end..]);
        cursor += blank;
        if blank == 0 && end == text.len() {
            if out.ends_with("\r\n\r\n") {
                out.truncate(out.len() - 2);
            } else if out.ends_with("\n\n") {
                out.truncate(out.len() - 1);
            }
        }
    }
    out.push_str(&text[cursor..]);
    out
}

/// A string as the Go host writes it: literal where TOML allows one, else basic.
pub(crate) fn quoted(text: &str) -> String {
    if !text.bytes().any(|byte| byte == b'\'' || byte < b' ' || byte == 0x7f) {
        return format!("'{text}'");
    }
    let mut out = String::from("\"");
    for found in text.chars() {
        match found {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if control < ' ' || control == '\u{7f}' => out.push_str(&format!("\\u{:04X}", u32::from(control))),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// The `[[roots]]` tables of `roots`, byte for byte as the Go host encodes them.
fn roots_block(roots: &[Root]) -> String {
    let table = |root: &Root| {
        let (name, path, access) = (quoted(&root.name), quoted(&root.path), quoted(&root.access));
        format!("[[roots]]\nname = {name}\npath = {path}\naccess = {access}\n")
    };
    roots.iter().map(table).collect::<Vec<_>>().join("\n")
}

fn root_value(root: &Root) -> Value {
    let mut table = Table::new();
    for (key, value) in [("name", &root.name), ("path", &root.path), ("access", &root.access)] {
        table.insert(key.to_owned(), Value::String(value.clone()));
    }
    Value::Table(table)
}

/// The document with its roots replaced by `roots`. When the text cannot be spliced so that it
/// means exactly that, the whole document is written anew and its comments are lost.
pub(crate) fn rewrite_roots(raw: &[u8], roots: &[Root]) -> Result<Vec<u8>> {
    let syntax = || invalid("", "invalid TOML syntax");
    let text = std::str::from_utf8(raw).map_err(|_| syntax())?;
    let mut expected: Table = text.parse().map_err(|_| syntax())?;
    let values: Vec<Value> = roots.iter().map(root_value).collect();
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let block = roots_block(roots).replace('\n', newline);
    if values.is_empty() {
        expected.remove("roots");
    } else {
        expected.insert("roots".to_owned(), Value::Array(values));
    }
    let spliced = splice(text, &spans(text), &block, newline);
    if spliced.parse::<Table>().is_ok_and(|got| got == expected) {
        return Ok(spliced.into_bytes());
    }
    Ok(toml::to_string(&expected).map_err(|_| syntax())?.into_bytes())
}

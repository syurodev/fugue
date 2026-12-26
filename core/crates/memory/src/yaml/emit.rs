//! A YAML encoder that writes the bytes `go.yaml.in/yaml/v3` writes for the two structures of an
//! exchange file (`testdata/export.json` is written by the Go code). One difference: a text with
//! U+2028 or U+2029 is double quoted with `\L` and `\P`, which every parser reads the same
//! (docs/adr/0016).

use std::fmt::Write as _;

use super::resolve::is_plain_text;
use crate::entry::Anchor;

/// The value of a field.
pub(crate) enum Value<'a> {
    Text(&'a str),
    Number(u64),
    Flag(bool),
    Texts(&'a [String]),
    Anchors(&'a [Anchor]),
}

/// A mapping with these fields in this order.
pub(crate) fn mapping(fields: &[(&str, Value<'_>)]) -> String {
    let mut out = String::new();
    for (key, value) in fields {
        out.push_str(key);
        out.push(':');
        match value {
            Value::Text(text) => scalar(&mut out, text, 4),
            // Writing to a string cannot fail.
            Value::Number(number) => drop(write!(out, " {number}")),
            Value::Flag(flag) => drop(write!(out, " {flag}")),
            Value::Texts([]) | Value::Anchors([]) => out.push_str(" []"),
            Value::Texts(texts) => {
                for text in *texts {
                    end_line(&mut out);
                    out.push_str("    -");
                    scalar(&mut out, text, 6);
                }
            }
            Value::Anchors(anchors) => {
                for anchor in *anchors {
                    end_line(&mut out);
                    out.push_str("    - root:");
                    scalar(&mut out, &anchor.root_name, 8);
                    for (key, text) in [("path", &anchor.rel_path), ("hash", &anchor.content_hash)] {
                        end_line(&mut out);
                        let _ = write!(out, "      {key}:");
                        scalar(&mut out, text, 8);
                    }
                }
            }
        }
        end_line(&mut out);
    }
    out
}

fn end_line(out: &mut String) {
    if !out.ends_with('\n') {
        out.push('\n');
    }
}

/// What a text allows.
struct Allowed {
    plain: bool,
    single: bool,
    block: bool,
}

/// ` <text>` in the style Go picks. `indent` is where the lines of a block start.
fn scalar(out: &mut String, text: &str, indent: usize) {
    out.push(' ');
    let allowed = analyze(text);
    if text.contains(['\u{2028}', '\u{2029}']) {
        double_quoted(out, text);
    } else if text.contains('\n') {
        if allowed.block {
            literal(out, text, indent);
        } else {
            double_quoted(out, text);
        }
    } else if !is_plain_text(text) {
        double_quoted(out, text);
    } else if allowed.plain {
        out.push_str(text);
    } else if allowed.single {
        out.push('\'');
        out.push_str(&text.replace('\'', "''"));
        out.push('\'');
    } else {
        double_quoted(out, text);
    }
}

fn is_break(c: char) -> bool {
    matches!(c, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// The characters libyaml writes as they are; no character above U+FFFF is one.
fn is_printable(c: char) -> bool {
    matches!(c, '\n' | ' '..='~' | '\u{a0}'..='\u{d7ff}' | '\u{e000}'..='\u{fefe}' | '\u{ff00}'..='\u{fffd}')
}

fn analyze(text: &str) -> Allowed {
    let chars: Vec<char> = text.chars().collect();
    let blank_at = |at: usize| chars.get(at).is_none_or(|&c| c == ' ' || c == '\t');
    let mut indicator = text.starts_with("---") || text.starts_with("...");
    let (mut breaks, mut special, mut tab, mut break_space, mut space_break) = (false, false, false, false, false);
    let mut after_blank = true;
    for (at, &c) in chars.iter().enumerate() {
        indicator |= match c {
            '#' | ',' | '[' | ']' | '{' | '}' | '&' | '*' | '!' | '|' | '>' | '\'' | '"' | '%' | '@' | '`' if at == 0 => true,
            '?' | '-' if at == 0 => blank_at(at + 1),
            ':' => blank_at(at + 1),
            '#' => after_blank,
            _ => false,
        };
        if c == '\t' {
            tab = true;
        } else if !is_printable(c) {
            special = true;
        }
        let previous = at.checked_sub(1).map(|at| chars[at]);
        if c == ' ' {
            break_space |= previous.is_some_and(is_break);
        } else if is_break(c) {
            breaks = true;
            space_break |= previous == Some(' ');
        }
        after_blank = c == ' ' || c == '\t' || c == '\0' || is_break(c);
    }
    let edge_space = chars.first() == Some(&' ') || chars.last() == Some(&' ');
    let edge_break = chars.first().copied().is_some_and(is_break) || chars.last().copied().is_some_and(is_break);
    let odd = space_break || tab || special;
    Allowed {
        plain: !(edge_space || edge_break || break_space || odd || breaks || indicator),
        single: !(break_space || odd),
        block: !(chars.last() == Some(&' ') || space_break || special),
    }
}

/// A block scalar. The only breaks it can hold here are line feeds: other ones are not printable
/// or were quoted.
fn literal(out: &mut String, text: &str, indent: usize) {
    out.push('|');
    if text.starts_with([' ', '\n']) {
        out.push('4');
    }
    match text.strip_suffix('\n') {
        None => out.push('-'),
        Some(rest) if rest.is_empty() || rest.ends_with('\n') => out.push('+'),
        Some(_) => {}
    }
    out.push('\n');
    let mut at_start = true;
    for c in text.chars() {
        if c == '\n' {
            out.push('\n');
            at_start = true;
            continue;
        }
        if at_start {
            out.extend(std::iter::repeat_n(' ', indent));
            at_start = false;
        }
        out.push(c);
    }
}

fn double_quoted(out: &mut String, text: &str) {
    // As libyaml: a text that starts with a byte order mark has every character escaped.
    let marked = text.starts_with('\u{feff}');
    out.push('"');
    for c in text.chars() {
        if is_printable(c) && !marked && !is_break(c) && c != '"' && c != '\\' {
            out.push(c);
            continue;
        }
        out.push('\\');
        let short = match c {
            '\0' => '0',
            '\x07' => 'a',
            '\x08' => 'b',
            '\t' => 't',
            '\n' => 'n',
            '\x0b' => 'v',
            '\x0c' => 'f',
            '\r' => 'r',
            '\x1b' => 'e',
            '"' => '"',
            '\\' => '\\',
            '\u{85}' => 'N',
            '\u{a0}' => '_',
            '\u{2028}' => 'L',
            '\u{2029}' => 'P',
            c => {
                let code = u32::from(c);
                // Writing to a string cannot fail.
                let _ = match code {
                    0..=0xff => write!(out, "x{code:02X}"),
                    0x100..=0xffff => write!(out, "u{code:04X}"),
                    _ => write!(out, "U{code:08X}"),
                };
                continue;
            }
        };
        out.push(short);
    }
    out.push('"');
}

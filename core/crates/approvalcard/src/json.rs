//! A JSON reader that reads strings as Go's `encoding/json` does (a lone surrogate is U+FFFD) and
//! keeps every number as written and every member in order. It does not recurse.

use std::str::Chars;

/// One token of a stream of JSON values.
pub(crate) enum Token<'a> {
    Open(char),
    Close(char),
    Key(String),
    Text(String),
    /// A number, `true`, `false` or `null`, as written.
    Literal(&'a str),
}

/// What may come next inside the innermost object or array.
#[derive(Clone, Copy, PartialEq)]
enum Expect {
    FirstValueOrClose,
    Value,
    FirstKeyOrClose,
    Key,
    CommaOrClose,
}

/// The tokens of a stream of values, or `None` when it is not valid JSON.
pub(crate) fn tokens(source: &str) -> Option<Vec<Token<'_>>> {
    let mut tokens = Vec::new();
    let mut open: Vec<(char, Expect)> = Vec::new();
    let mut rest = source;
    loop {
        rest = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        let Some(c) = rest.chars().next() else { return open.is_empty().then_some(tokens) };
        let expect = open.last().map(|(_, expect)| *expect);
        match c {
            '}' | ']' => {
                let (kind, expect) = open.pop()?;
                let empty = matches!(expect, Expect::FirstKeyOrClose | Expect::FirstValueOrClose);
                if (kind == '{') != (c == '}') || !(empty || expect == Expect::CommaOrClose) {
                    return None;
                }
                tokens.push(Token::Close(c));
                rest = &rest[1..];
            }
            ',' => {
                let (kind, expect) = open.last_mut()?;
                if *expect != Expect::CommaOrClose {
                    return None;
                }
                *expect = if *kind == '{' { Expect::Key } else { Expect::Value };
                rest = &rest[1..];
            }
            _ if matches!(expect, Some(Expect::Key | Expect::FirstKeyOrClose)) => {
                let (key, after) = string(rest)?;
                rest = after.trim_start_matches([' ', '\t', '\r', '\n']).strip_prefix(':')?;
                tokens.push(Token::Key(key));
                open.last_mut()?.1 = Expect::Value;
            }
            _ => {
                if expect == Some(Expect::CommaOrClose) {
                    return None;
                }
                if let Some((_, expect)) = open.last_mut() {
                    *expect = Expect::CommaOrClose;
                }
                if c == '{' || c == '[' {
                    open.push((c, if c == '{' { Expect::FirstKeyOrClose } else { Expect::FirstValueOrClose }));
                    tokens.push(Token::Open(c));
                    rest = &rest[1..];
                } else if c == '"' {
                    let (text, after) = string(rest)?;
                    tokens.push(Token::Text(text));
                    rest = after;
                } else {
                    let (literal, after) = literal(rest)?;
                    tokens.push(Token::Literal(literal));
                    rest = after;
                }
            }
        }
    }
}

fn literal(source: &str) -> Option<(&str, &str)> {
    for word in ["true", "false", "null"] {
        if let Some(after) = source.strip_prefix(word) {
            return Some((word, after));
        }
    }
    let bytes = source.as_bytes();
    let digits = |from: usize| from + bytes.get(from..).map_or(0, |rest| rest.iter().take_while(|b| b.is_ascii_digit()).count());
    let start = usize::from(bytes.first() == Some(&b'-'));
    let mut end = match bytes.get(start) {
        Some(b'0') => start + 1,
        Some(b'1'..=b'9') => digits(start),
        _ => return None,
    };
    if bytes.get(end) == Some(&b'.') {
        let after = digits(end + 1);
        if after == end + 1 {
            return None;
        }
        end = after;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let from = end + 1 + usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        end = digits(from);
        if end == from {
            return None;
        }
    }
    Some(source.split_at(end))
}

fn hex4(chars: &mut Chars<'_>) -> Option<u32> {
    (0..4).try_fold(0, |value, _| Some(value * 16 + chars.next()?.to_digit(16)?))
}

fn string(source: &str) -> Option<(String, &str)> {
    let mut chars = source.strip_prefix('"')?.chars();
    let mut out = String::new();
    loop {
        match chars.next()? {
            '"' => return Some((out, chars.as_str())),
            '\\' => match chars.next()? {
                c @ ('"' | '\\' | '/') => out.push(c),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{C}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => out.push(escaped(&mut chars)?),
                _ => return None,
            },
            c if u32::from(c) < 0x20 => return None,
            c => out.push(c),
        }
    }
}

/// The character of a `\u` escape, with the second half of a surrogate pair when it follows.
fn escaped(chars: &mut Chars<'_>) -> Option<char> {
    let first = hex4(chars)?;
    if (0xD800..0xDC00).contains(&first) {
        let mut ahead = chars.clone();
        if ahead.next() == Some('\\') && ahead.next() == Some('u') {
            if let Some(second @ 0xDC00..=0xDFFF) = hex4(&mut ahead) {
                *chars = ahead;
                return char::from_u32(0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00));
            }
        }
    }
    Some(char::from_u32(first).unwrap_or(char::REPLACEMENT_CHARACTER))
}

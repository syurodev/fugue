//! JSON as the Go host reads it. The scanner never recurses, keeps number text as written and
//! replaces a lone surrogate; a [`Value`] is a validated slice of the text that is read lazily, so
//! no tree is built for hostile input.

mod write;

use std::borrow::Cow;

pub(crate) use write::{compact, depth_within, indent, quote, strip_space};

/// How deep a value may nest before it is no value at all.
const MAX_DEPTH: usize = 10_000;

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

fn skip_space(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(|&b| is_space(b)) {
        at += 1;
    }
    at
}

/// The byte after the string that starts at `at`.
fn string_end(bytes: &[u8], mut at: usize) -> Option<usize> {
    if bytes.get(at) != Some(&b'"') {
        return None;
    }
    at += 1;
    loop {
        match *bytes.get(at)? {
            b'"' => return Some(at + 1),
            b'\\' => match *bytes.get(at + 1)? {
                b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => at += 2,
                b'u' => {
                    let digits = bytes.get(at + 2..at + 6)?;
                    if !digits.iter().all(u8::is_ascii_hexdigit) {
                        return None;
                    }
                    at += 6;
                }
                _ => return None,
            },
            0..=0x1f => return None,
            _ => at += 1,
        }
    }
}

fn digits_end(bytes: &[u8], mut at: usize) -> Option<usize> {
    let start = at;
    while bytes.get(at).is_some_and(u8::is_ascii_digit) {
        at += 1;
    }
    (at > start).then_some(at)
}

fn number_end(bytes: &[u8], mut at: usize) -> Option<usize> {
    if bytes.get(at) == Some(&b'-') {
        at += 1;
    }
    at = if bytes.get(at) == Some(&b'0') { at + 1 } else { digits_end(bytes, at)? };
    if bytes.get(at) == Some(&b'.') {
        at = digits_end(bytes, at + 1)?;
    }
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(bytes.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        at = digits_end(bytes, at)?;
    }
    Some(at)
}

/// The byte after a string, number or literal. With `finite`, a number too large for a double is
/// refused.
fn scalar_end(bytes: &[u8], at: usize, finite: bool) -> Option<usize> {
    let literal = |word: &[u8]| bytes.get(at..)?.starts_with(word).then_some(at + word.len());
    match *bytes.get(at)? {
        b'"' => string_end(bytes, at),
        b't' => literal(b"true"),
        b'f' => literal(b"false"),
        b'n' => literal(b"null"),
        b'-' | b'0'..=b'9' => {
            let end = number_end(bytes, at)?;
            if finite {
                let number: f64 = std::str::from_utf8(bytes.get(at..end)?).ok()?.parse().ok()?;
                number.is_finite().then_some(end)
            } else {
                Some(end)
            }
        }
        _ => None,
    }
}

/// The byte after `"key":` and the space around it.
fn key_end(bytes: &[u8], at: usize) -> Option<usize> {
    let colon = skip_space(bytes, string_end(bytes, at)?);
    (bytes.get(colon) == Some(&b':')).then(|| skip_space(bytes, colon + 1))
}

/// The byte after the value that starts at `at`, which holds no space.
fn value_end(bytes: &[u8], mut at: usize, finite: bool) -> Option<usize> {
    let mut open: Vec<u8> = Vec::new();
    loop {
        match *bytes.get(at)? {
            byte @ (b'{' | b'[') => {
                if open.len() >= MAX_DEPTH {
                    return None;
                }
                let close = if byte == b'{' { b'}' } else { b']' };
                at = skip_space(bytes, at + 1);
                if bytes.get(at) != Some(&close) {
                    open.push(close);
                    if close == b'}' {
                        at = key_end(bytes, at)?;
                    }
                    continue;
                }
                at += 1;
            }
            _ => at = scalar_end(bytes, at, finite)?,
        }
        // A value ended: close every container it ends, or go on to the next value.
        loop {
            let Some(&close) = open.last() else { return Some(at) };
            at = skip_space(bytes, at);
            let byte = *bytes.get(at)?;
            if byte == close {
                open.pop();
                at += 1;
                continue;
            }
            if byte != b',' {
                return None;
            }
            at = skip_space(bytes, at + 1);
            if close == b'}' {
                at = key_end(bytes, at)?;
            }
            break;
        }
    }
}

/// The content of a validated string literal.
fn decode(literal: &str) -> Cow<'_, str> {
    let body = literal.get(1..literal.len().saturating_sub(1)).unwrap_or("");
    if !body.contains('\\') {
        return Cow::Borrowed(body);
    }
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(at) = rest.find('\\') {
        out.push_str(rest.get(..at).unwrap_or(""));
        let escape = rest.as_bytes().get(at + 1).copied();
        rest = rest.get(at + 2..).unwrap_or("");
        match escape {
            Some(b'b') => out.push('\u{8}'),
            Some(b'f') => out.push('\u{c}'),
            Some(b'n') => out.push('\n'),
            Some(b'r') => out.push('\r'),
            Some(b't') => out.push('\t'),
            Some(b'u') => out.push(decode_unit(&mut rest)),
            Some(byte) => out.push(char::from(byte)),
            None => {}
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn hex4(text: &str) -> Option<u32> {
    text.get(..4).and_then(|digits| u32::from_str_radix(digits, 16).ok())
}

/// The character of a `\u` escape, joining a surrogate pair; a lone surrogate is U+FFFD.
fn decode_unit(rest: &mut &str) -> char {
    let high = hex4(rest).unwrap_or(0xfffd);
    *rest = rest.get(4..).unwrap_or("");
    if (0xd800..0xdc00).contains(&high) {
        if let Some(low) = rest.strip_prefix("\\u").and_then(hex4).filter(|low| (0xdc00..0xe000).contains(low)) {
            *rest = rest.get(6..).unwrap_or("");
            return char::from_u32(0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00)).unwrap_or('\u{fffd}');
        }
    }
    char::from_u32(high).unwrap_or('\u{fffd}')
}

/// One validated JSON value: its text without surrounding space.
#[derive(Clone, Copy)]
pub(crate) struct Value<'a>(&'a str);

/// What the first byte of a value says it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Type {
    Null,
    Bool,
    Number,
    String,
    Array,
    Object,
}

impl<'a> Value<'a> {
    /// The one value the whole text is, its numbers not converted.
    pub fn exact(text: &'a str) -> Option<Self> {
        Self::whole(text, false)
    }

    /// The one value the whole text is, as decoding into Go's `any` accepts it.
    pub fn decoded(text: &'a str) -> Option<Self> {
        Self::whole(text, true)
    }

    fn whole(text: &'a str, finite: bool) -> Option<Self> {
        let bytes = text.as_bytes();
        let start = skip_space(bytes, 0);
        let end = value_end(bytes, start, finite)?;
        if skip_space(bytes, end) != bytes.len() {
            return None;
        }
        text.get(start..end).map(Self)
    }

    /// The first value of the text, when what follows it is nothing or a closing bracket: what a Go
    /// decoder takes for one value with no more to come.
    pub fn first(text: &'a str) -> Option<Self> {
        let bytes = text.as_bytes();
        let start = skip_space(bytes, 0);
        let end = value_end(bytes, start, false)?;
        match bytes.get(skip_space(bytes, end)) {
            None | Some(b']' | b'}') => text.get(start..end).map(Self),
            _ => None,
        }
    }

    pub fn raw(self) -> &'a str {
        self.0
    }

    pub fn kind(self) -> Type {
        match self.0.as_bytes().first() {
            Some(b'{') => Type::Object,
            Some(b'[') => Type::Array,
            Some(b'"') => Type::String,
            Some(b't' | b'f') => Type::Bool,
            Some(b'n') | None => Type::Null,
            Some(_) => Type::Number,
        }
    }

    pub fn is_null(self) -> bool {
        self.kind() == Type::Null
    }

    /// The text of a string; `None` for any other value.
    pub fn string(self) -> Option<Cow<'a, str>> {
        (self.kind() == Type::String).then(|| decode(self.0))
    }

    /// The elements of an array; nothing for any other value.
    pub fn elements(self) -> Elements<'a> {
        let at = if self.kind() == Type::Array { 1 } else { self.0.len() };
        Elements { text: self.0, at }
    }

    /// The members of an object, in the order written, repeats included.
    pub fn members(self) -> Members<'a> {
        let at = if self.kind() == Type::Object { 1 } else { self.0.len() };
        Members { text: self.0, at }
    }

    /// The last member called `key`.
    pub fn get(self, key: &str) -> Option<Value<'a>> {
        self.members().filter(|(name, _)| name == key).last().map(|(_, value)| value)
    }
}

pub(crate) struct Elements<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Iterator for Elements<'a> {
    type Item = Value<'a>;

    fn next(&mut self) -> Option<Value<'a>> {
        let bytes = self.text.as_bytes();
        let mut at = skip_space(bytes, self.at);
        if bytes.get(at) == Some(&b',') {
            at = skip_space(bytes, at + 1);
        }
        let end = value_end(bytes, at, false)?;
        self.at = end;
        self.text.get(at..end).map(Value)
    }
}

pub(crate) struct Members<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Iterator for Members<'a> {
    type Item = (Cow<'a, str>, Value<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let bytes = self.text.as_bytes();
        let mut at = skip_space(bytes, self.at);
        if bytes.get(at) == Some(&b',') {
            at = skip_space(bytes, at + 1);
        }
        let name_end = string_end(bytes, at)?;
        let start = key_end(bytes, at)?;
        let end = value_end(bytes, start, false)?;
        self.at = end;
        Some((decode(self.text.get(at..name_end)?), Value(self.text.get(start..end)?)))
    }
}

/// The members of the object `text` starts with, read as a Go token stream reads them: the object
/// ends at the first closing bracket of either kind, and what follows it is not looked at.
pub(crate) fn stream_object(text: &str) -> Option<Vec<(Cow<'_, str>, Value<'_>)>> {
    let bytes = text.as_bytes();
    let mut at = skip_space(bytes, 0);
    if bytes.get(at) != Some(&b'{') {
        return None;
    }
    at += 1;
    let mut members = Vec::new();
    loop {
        at = skip_space(bytes, at);
        match *bytes.get(at)? {
            b']' | b'}' => return Some(members),
            b',' if !members.is_empty() => at = skip_space(bytes, at + 1),
            _ if members.is_empty() => {}
            _ => return None,
        }
        let name_end = string_end(bytes, at)?;
        let start = key_end(bytes, at)?;
        let end = value_end(bytes, start, false)?;
        members.push((decode(text.get(at..name_end)?), Value(text.get(start..end)?)));
        at = end;
    }
}

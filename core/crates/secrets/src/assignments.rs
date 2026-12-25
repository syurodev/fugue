//! `KEY=value` and `"key": value` lines whose key names a secret; the first one of each line.

use std::sync::LazyLock;

use regex::Regex;

use crate::detector::{Finding, Kind};

/// Go's `unicode.IsLetter`, `IsUpper`, `IsLower` and `IsDigit`.
struct Classes {
    letter: Option<Regex>,
    upper: Option<Regex>,
    lower: Option<Regex>,
    digit: Option<Regex>,
    unassigned: Option<Regex>,
}

static CLASSES: LazyLock<Classes> = LazyLock::new(|| Classes {
    letter: Regex::new(r"^\p{L}$").ok(),
    upper: Regex::new(r"^\p{Lu}$").ok(),
    lower: Regex::new(r"^\p{Ll}$").ok(),
    digit: Regex::new(r"^\p{Nd}$").ok(),
    unassigned: Regex::new(r"^\p{Cn}$").ok(),
});

/// `ascii` answers for an ASCII character, which spares it the regex.
fn is(class: &Option<Regex>, ascii: fn(&char) -> bool, c: char) -> bool {
    if c.is_ascii() {
        return ascii(&c);
    }
    class.as_ref().is_some_and(|re| re.is_match(c.encode_utf8(&mut [0; 4])))
}

/// A camel-case boundary before `b[i]`.
fn ascii_boundary(b: &[u8], i: usize) -> bool {
    if !b[i].is_ascii_uppercase() || i == 0 {
        return false;
    }
    let prev = b[i - 1];
    prev.is_ascii_lowercase() || prev.is_ascii_digit() || (b.get(i + 1).is_some_and(u8::is_ascii_lowercase) && prev.is_ascii_uppercase())
}

/// `apiKey` to `API_KEY`.
fn normalize(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    if name.is_ascii() {
        let b = name.as_bytes();
        for (i, &byte) in b.iter().enumerate() {
            if ascii_boundary(b, i) {
                out.push('_');
            }
            out.push(char::from(byte.to_ascii_uppercase()));
        }
        return out;
    }
    let chars: Vec<char> = name.chars().collect();
    let c = &*CLASSES;
    for (i, &r) in chars.iter().enumerate() {
        if i > 0 && is(&c.upper, char::is_ascii_uppercase, r) {
            let prev = chars[i - 1];
            let before_word = chars.get(i + 1).is_some_and(|&n| is(&c.lower, char::is_ascii_lowercase, n))
                && is(&c.upper, char::is_ascii_uppercase, prev);
            if is(&c.lower, char::is_ascii_lowercase, prev) || is(&c.digit, char::is_ascii_digit, prev) || before_word {
                out.push('_');
            }
        }
        // Go maps one character to one character.
        let mut upper = r.to_uppercase();
        match (upper.next(), upper.next()) {
            (Some(one), None) => out.push(one),
            _ => out.push(r),
        }
    }
    out
}

/// Go's Unicode tables may be newer than the ones here, which would split a word elsewhere: the
/// name counts with and without the camel-case split.
pub(crate) fn sensitive_name(name: &str) -> bool {
    names_secret(&normalize(name)) || names_secret(&name.to_uppercase())
}

fn names_secret(name: &str) -> bool {
    ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL", "PRIVATE"].iter().any(|part| name.contains(part))
        || name.ends_with("_KEY")
        || name.starts_with("AWS_")
}

pub(crate) fn find(text: &str, push: &mut impl FnMut(Finding)) {
    let mut offset = 0;
    for line in text.split('\n') {
        if let Some((key, start, end)) = assignment(line) {
            if start < end && sensitive_name(key) && !skip_value(&line[start..end]) {
                push(Finding { start: offset + start, end: offset + end, kind: Kind::Assigned });
            }
        }
        offset += line.len() + 1;
    }
}

/// The key of a line and the span of its value.
fn assignment(line: &str) -> Option<(&str, usize, usize)> {
    if !line.contains(['=', ':']) {
        return None;
    }
    let mut trimmed = line.trim_start_matches([' ', '\t', '\r', '{']);
    if let Some(rest) = trimmed.strip_prefix("export ") {
        trimmed = rest.trim_start_matches([' ', '\t']);
    }
    let offset = line.len() - trimmed.len();
    let key_end = trimmed.find(['=', ':'])?;
    let key = trimmed[..key_end].trim().trim_matches(['"', '\'']);
    if !valid_key(key) {
        return None;
    }
    let rest = &trimmed[key_end + 1..];
    let value = rest.trim();
    let start = offset + key_end + 1 + (rest.len() - rest.trim_start().len());
    match value.as_bytes().first() {
        None => Some((key, start, start)),
        Some(&quote @ (b'"' | b'\'')) => quoted(value, quote).map(|len| (key, start + 1, start + len)),
        Some(_) => Some((key, start, start + value.len())),
    }
}

/// The offset of the closing quote, when only a separator follows it.
fn quoted(value: &str, quote: u8) -> Option<usize> {
    let bytes = value.as_bytes();
    let mut i = 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == quote {
            let tail = value[i + 1..].trim();
            return (tail.is_empty() || tail.starts_with(',') || tail == "}").then_some(i);
        }
        i += 1;
    }
    None
}

/// A character that is unassigned here counts: the Go host may know it as a letter.
fn valid_key(key: &str) -> bool {
    let c = &*CLASSES;
    let part = |i: usize, r: char| {
        r == '_'
            || is(&c.letter, char::is_ascii_alphabetic, r)
            || (i > 0 && is(&c.digit, char::is_ascii_digit, r))
            || (!r.is_ascii() && is(&c.unassigned, |_| false, r))
    };
    !key.is_empty() && key.char_indices().all(|(i, r)| part(i, r))
}

/// Values that are plainly not a secret: short, code, placeholders.
fn skip_value(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else { return true };
    if value.chars().count() < 4 || value.contains(['(', ')', '[', ']', '{', '}', '<', '>', '$']) || value.contains(char::is_whitespace) {
        return true;
    }
    ["true", "null", "dummy", "false", "example", "changeme", "placeholder"].iter().any(|word| value.eq_ignore_ascii_case(word))
        || chars.all(|c| c == first)
        || (value.len() < 8 && value.bytes().all(|b| b.is_ascii_digit()))
}

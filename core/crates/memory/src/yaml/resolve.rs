//! Whether `go.yaml.in/yaml/v3` writes a text without quotes: it must not read back as a null,
//! a bool, a number or a time, in YAML 1.2 or 1.1.

use std::sync::OnceLock;

use regex::Regex;

use crate::time::{valid_date, Cursor};

/// Words that mean something: YAML 1.2 nulls, bools and floats, and the 1.1 bools.
const WORDS: &str = "true True TRUE false False FALSE ~ null Null NULL .nan .NaN .NAN .inf .Inf .INF +.inf +.Inf +.INF -.inf -.Inf \
-.INF y Y yes Yes YES on On ON n N no No NO off Off OFF";

struct Patterns {
    float: Regex,
    base_sixty: Regex,
    hex: Regex,
    octal: Regex,
    binary: Regex,
}

fn patterns() -> Option<&'static Patterns> {
    static PATTERNS: OnceLock<Option<Patterns>> = OnceLock::new();
    PATTERNS
        .get_or_init(|| {
            Some(Patterns {
                float: Regex::new(r"^[-+]?(\.[0-9]+|[0-9]+(\.[0-9]*)?)([eE][-+]?[0-9]+)?$").ok()?,
                base_sixty: Regex::new(r"^[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+(?:\.[0-9_]*)?$").ok()?,
                hex: Regex::new(r"^[-+]?0[xX]([0-9a-fA-F]+)$").ok()?,
                octal: Regex::new(r"^(?:[-+]?0[oO]|0o[-+])([0-7]+)$").ok()?,
                binary: Regex::new(r"^(?:[-+]?0[bB]|0b[-+])([01]+)$").ok()?,
            })
        })
        .as_ref()
}

/// Whether `text` may be written plain. Without the patterns, nothing is.
pub(super) fn is_plain_text(text: &str) -> bool {
    if text.is_empty() || WORDS.split_ascii_whitespace().any(|word| word == text) {
        return false;
    }
    let Some(patterns) = patterns() else { return false };
    if patterns.base_sixty.is_match(text) {
        return false;
    }
    match text.as_bytes().first() {
        Some(b'.') => !is_float(patterns, text),
        Some(b'0'..=b'9' | b'+' | b'-') => !(is_time(text) || is_number(patterns, &text.replace('_', ""))),
        _ => true,
    }
}

fn is_float(patterns: &Patterns, text: &str) -> bool {
    patterns.float.is_match(text) && text.parse::<f64>().is_ok_and(f64::is_finite)
}

fn is_number(patterns: &Patterns, text: &str) -> bool {
    let based = [(&patterns.hex, 16), (&patterns.octal, 8), (&patterns.binary, 2)];
    let fits = based.iter().any(|(pattern, radix)| {
        pattern.captures(text).and_then(|found| found.get(1)).is_some_and(|digits| {
            u64::from_str_radix(digits.as_str(), *radix).is_ok_and(|value| value <= i64::MAX as u64 || text.starts_with('0'))
        })
    });
    fits || is_float(patterns, text)
}

/// The dates and times of YAML 1.1 that Go's parser accepts.
fn is_time(text: &str) -> bool {
    time(text.as_bytes()).is_some()
}

fn time(text: &[u8]) -> Option<()> {
    let mut at = Cursor(text);
    let year = at.number(4, 4)?;
    at.literal(b'-')?;
    let month = at.number(1, 2)?;
    at.literal(b'-')?;
    let day = at.number(1, 2)?;
    if !valid_date(year, month, day) {
        return None;
    }
    if at.0.is_empty() {
        return Some(());
    }
    let zoned = match at.0.first() {
        Some(b'T' | b't') => true,
        Some(b' ') => false,
        _ => return None,
    };
    at.0 = &at.0[1..];
    let hour = at.number(1, 2)?;
    at.literal(b':')?;
    let minute = at.number(1, 2)?;
    at.literal(b':')?;
    let second = at.number(1, 2)?;
    at.fraction();
    if zoned {
        at.offset()?;
    }
    (at.0.is_empty() && hour < 24 && minute < 60 && second < 60).then_some(())
}

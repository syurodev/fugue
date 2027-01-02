//! The rule of each field kind for one value.

use unicode_normalization::UnicodeNormalization;

use crate::screen::{Field, Kind};
use crate::text::is_clean;
use crate::value::Value;

/// Text in the one form a sent value has (NFC). A module compares a name of its own with a value of
/// a draft in this form, or two spellings that look the same would differ.
pub fn normalized(text: &str) -> String {
    text.nfc().collect()
}

/// The value as normalised (NFC) text and as sent, or `None` when the field takes no such value.
/// A host name must be ASCII as sent: normalisation would turn a look-alike into a letter and so
/// name another host.
pub(crate) fn clean(field: &Field, raw: &Value) -> Option<(String, String)> {
    let sent = match (&field.kind, raw) {
        (_, Value::Text(text)) => text.clone(),
        (Kind::Int { .. }, Value::Int(number)) => number.to_string(),
        (Kind::Bool, Value::Bool(value)) => value.to_string(),
        _ => return None,
    };
    let multiline = matches!(field.kind, Kind::Multiline { .. });
    let text = if multiline { sent.replace("\r\n", "\n") } else { sent.clone() };
    if field.kind == Kind::HostName && !text.is_ascii() {
        return None;
    }
    let composed = normalized(&text);
    // Newline and tab are the two control characters a multiline value keeps.
    let shows = if multiline { composed.split(['\n', '\t']).all(is_clean) } else { is_clean(&composed) };
    shows.then_some((composed, sent))
}

/// The cleaned text as the value of its kind, or `None` when the kind refuses it. A list is not
/// one text.
pub(crate) fn typed(kind: &Kind, text: &str) -> Option<Value> {
    let kept = || Some(Value::Text(text.to_string()));
    match kind {
        Kind::Int { min, max } => int(text, *min, *max).map(Value::Int),
        Kind::Bool => match text {
            "true" => Some(Value::Bool(true)),
            "false" => Some(Value::Bool(false)),
            _ => None,
        },
        Kind::Enum(values) if values.contains(&text) => kept(),
        Kind::Enum(_) | Kind::List(_) => None,
        Kind::Path | Kind::Ref | Kind::SecretRef if text.is_empty() => None,
        Kind::Text | Kind::HostName | Kind::Path | Kind::Ref | Kind::Multiline { .. } | Kind::SecretRef => kept(),
    }
}

/// Decimal digits, with a `-` only where the range goes below zero: no `+`, space or exponent.
fn int(text: &str, min: i64, max: i64) -> Option<i64> {
    let digits = match text.strip_prefix('-') {
        Some(_) if min >= 0 => return None,
        Some(digits) => digits,
        None => text,
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|number| (min..=max).contains(number))
}

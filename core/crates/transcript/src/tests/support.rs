//! Reading the Go vectors: Go's field names, its zero values and its zero time.

use std::sync::Arc;
use std::time::SystemTime;

use serde::{Deserialize, Deserializer, Serializer};
use serde_json::{Map, Value};

use crate::item::Kind;
use crate::row::Phase;
use crate::time::parse_row_time;
use crate::view::FileSummary;

pub(crate) fn go_time<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<SystemTime>, D::Error> {
    let text = String::deserialize(deserializer)?;
    Ok(parse_row_time(&text).filter(|_| !text.starts_with("0001-01-01T00:00:00")))
}

pub(crate) fn kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Kind, D::Error> {
    Ok(Kind::parse(&String::deserialize(deserializer)?))
}

#[derive(Deserialize)]
struct Summary {
    header: String,
    added: usize,
    removed: usize,
}

pub(crate) fn files<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<FileSummary>, D::Error> {
    let files = Vec::<Summary>::deserialize(deserializer)?;
    Ok(files.into_iter().map(|f| FileSummary { header: f.header, added: f.added, removed: f.removed }).collect())
}

pub(crate) fn phase<S: Serializer>(phase: &Phase, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(phase.as_str())
}

pub(crate) fn shared_text<S: Serializer>(text: &Arc<str>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(text)
}

fn snake(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let before = i.checked_sub(1).and_then(|i| chars.get(i));
        let after = chars.get(i + 1);
        let starts = c.is_ascii_uppercase()
            && before.is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_uppercase() && after.is_some_and(char::is_ascii_lowercase));
        if starts {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// A Go input as Rust reads it: snake-case field names and no nulls. The keys of a Go map stay.
pub(crate) fn rust_input(value: &Value) -> Value {
    match value {
        Value::Object(members) => Value::Object(
            members
                .iter()
                .filter(|(_, member)| !member.is_null())
                .map(|(key, member)| {
                    let member = match (key.as_str(), member) {
                        ("KnownParents", _) => member.clone(),
                        ("Resumed", Value::Object(by_id)) => {
                            Value::Object(by_id.iter().map(|(id, item)| (id.clone(), rust_input(item))).collect())
                        }
                        _ => rust_input(member),
                    };
                    (snake(key), member)
                })
                .collect(),
        ),
        Value::Array(elements) => Value::Array(elements.iter().map(rust_input).collect()),
        other => other.clone(),
    }
}

/// The length past which a result is compared as its length and hash.
const LONG_STRING: usize = 200;

fn is_zero(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(on) => !on,
        Value::Number(number) => number.as_i64() == Some(0),
        Value::String(text) => text.is_empty(),
        Value::Array(elements) => elements.is_empty(),
        Value::Object(members) => members.is_empty(),
    }
}

/// A result in the shape the vectors have: keys without case or `_`, no zero values, long strings as
/// their length and hash.
pub(crate) fn comparable(value: &Value) -> Value {
    match value {
        Value::Object(members) => {
            let kept: Map<String, Value> = members
                .iter()
                .map(|(key, member)| (key.replace('_', "").to_lowercase(), comparable(member)))
                .filter(|(_, member)| !is_zero(member))
                .collect();
            Value::Object(kept)
        }
        Value::Array(elements) => Value::Array(elements.iter().map(comparable).collect()),
        // Already shortened by the Go writer.
        Value::String(text) if text.len() > LONG_STRING => {
            let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
            Value::String(format!("#{}:{hash:016x}", text.len()))
        }
        other => other.clone(),
    }
}

/// [`comparable`] of a whole result: a zero one is null.
pub(crate) fn whole(value: &Value) -> Value {
    let value = comparable(value);
    if is_zero(&value) {
        Value::Null
    } else {
        value
    }
}

/// The first place two results differ.
pub(crate) fn difference(want: &Value, got: &Value, path: &str) -> Option<String> {
    match (want, got) {
        (Value::Object(want), Value::Object(got)) => {
            let mut keys: Vec<&String> = want.keys().chain(got.keys()).collect();
            keys.sort();
            keys.dedup();
            keys.into_iter().find_map(|key| {
                let at = format!("{path}.{key}");
                difference(want.get(key).unwrap_or(&Value::Null), got.get(key).unwrap_or(&Value::Null), &at)
            })
        }
        (Value::Array(want), Value::Array(got)) if want.len() == got.len() => {
            want.iter().zip(got).enumerate().find_map(|(i, (want, got))| difference(want, got, &format!("{path}[{i}]")))
        }
        _ => (want != got).then(|| format!("{path}: want {want} got {got}")),
    }
}

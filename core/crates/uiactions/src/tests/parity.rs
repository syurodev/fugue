//! `testdata/parity.json` is what `internal/uiactions` made of names and values, as recorded.

use serde_json::Value as Json;

use crate::rules::{clean, typed};
use crate::text::is_secret_name;
use crate::{Field, Kind, Value, DEFAULT_FIELD_BYTES};

/// The fields of the recording, in the kinds of today.
fn field(name: &str) -> Field {
    let kind = match name {
        "int" => Kind::Int { min: 1, max: 65535 },
        "any" => Kind::Int { min: 0, max: 999_999_999 },
        "enum" => Kind::Enum(&["a", "B"]),
        "bool" => Kind::Bool,
        "path" => Kind::Path,
        "host" => Kind::HostName,
        _ => Kind::Text,
    };
    let max_bytes = if name == "text" { 16 } else { DEFAULT_FIELD_BYTES };
    Field::new("value", "Value", kind).max_bytes(max_bytes)
}

fn sent(raw: &Json) -> Value {
    match raw {
        Json::String(text) => Value::Text(text.clone()),
        Json::Number(number) => number.as_i64().map_or(Value::Other, Value::Int),
        Json::Bool(value) => Value::Bool(*value),
        _ => Value::Other,
    }
}

/// The value as the recording writes it.
fn written(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Int(number) => number.to_string(),
        Value::Bool(value) => value.to_string(),
        Value::List(_) | Value::Other => String::new(),
    }
}

#[test]
fn names_and_values_are_judged_as_the_go_host_does() {
    // A lone surrogate is one the Go host reads as U+FFFD; the reader here refuses the whole
    // document, so the case is given as that character.
    let source = include_str!("../../testdata/parity.json").replace("\\ud800", "\\ufffd");
    let vectors: Json = serde_json::from_str(&source).unwrap_or_else(|err| panic!("parity.json: {err}"));
    let names = vectors["names"].as_array().map_or(&[][..], Vec::as_slice);
    assert!(!names.is_empty());
    // Nothing the Go host calls a secret passes here, and these are refused here alone.
    let mut stricter = Vec::new();
    for case in names {
        let name = case["name"].as_str().unwrap_or_default();
        if is_secret_name(name) && case["secret"] != true {
            stricter.push(name);
        } else {
            assert_eq!(is_secret_name(name), case["secret"] == true, "{name}");
        }
    }
    assert_eq!(stricter, ["passwd", "api_key", "private_key", "credential"]);
    let values = vectors["values"].as_array().map_or(&[][..], Vec::as_slice);
    assert!(values.len() > 300);
    for case in values {
        let name = case["field"].as_str().unwrap_or_default();
        let field = field(name);
        let got = match clean(&field, &sent(&case["raw"])) {
            None => ("invalid_value", String::new()),
            Some((text, _)) if text.len() > field.max_bytes => ("too_large", String::new()),
            Some((text, _)) => match typed(&field.kind, &text) {
                None => ("invalid_value", String::new()),
                Some(value) => ("", written(&value)),
            },
        };
        let want = (case["code"].as_str().unwrap_or_default(), case["value"].as_str().unwrap_or_default().to_string());
        assert_eq!(got, want, "{name} {}", case["raw"]);
    }
}

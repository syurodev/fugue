//! `testdata/parity.json` is what `internal/uiactions` makes of names and values
//! (`rust_parity_test.go` keeps it current).

use serde_json::Value;

use crate::draft::{normalize, type_allows};
use crate::{is_secret_name, DraftValue, Field, FieldType, DEFAULT_FIELD_BYTES};

fn field(name: &str) -> Field {
    let kind = match name {
        "int" | "any" => FieldType::Int,
        "enum" => FieldType::Enum,
        "bool" => FieldType::Bool,
        "path" => FieldType::Path,
        _ => FieldType::Text,
    };
    let mut field = Field::new(name, kind);
    field.max_bytes = if name == "text" { 16 } else { DEFAULT_FIELD_BYTES };
    field.host = name == "host";
    if name == "int" {
        (field.min, field.max) = (1, 65535);
    }
    if name == "enum" {
        field.values = vec!["a".to_string(), "B".to_string()];
    }
    field
}

fn sent(raw: &Value) -> DraftValue {
    match raw {
        Value::String(text) => DraftValue::Text(text.clone()),
        Value::Number(number) => DraftValue::Number(number.to_string()),
        Value::Bool(value) => DraftValue::Bool(*value),
        _ => DraftValue::Other,
    }
}

#[test]
fn names_and_values_are_judged_as_the_go_host_does() {
    // A lone surrogate is one the Go host reads as U+FFFD; the reader here refuses the whole
    // document, so the case is given as that character.
    let source = include_str!("../../testdata/parity.json").replace("\\ud800", "\\ufffd");
    let vectors: Value = serde_json::from_str(&source).unwrap_or_else(|err| panic!("parity.json: {err}"));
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
        let field = field(case["field"].as_str().unwrap_or_default());
        let got = match normalize(&field, &sent(&case["raw"])) {
            None => ("invalid_value", String::new()),
            Some((value, _)) if value.len() > field.max_bytes => ("too_large", String::new()),
            Some((value, _)) if !type_allows(&field, &value) => ("invalid_value", String::new()),
            Some((value, _)) => ("", value),
        };
        let want = (case["code"].as_str().unwrap_or_default(), case["value"].as_str().unwrap_or_default().to_string());
        assert_eq!(got, want, "{} {}", field.name, case["raw"]);
    }
}

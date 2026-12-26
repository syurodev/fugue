//! Tests of the flattening of the effective configuration and its bounds.

use super::*;

fn string(text: &str) -> PbValue {
    PbValue { kind: Some(Kind::StringValue(text.into())) }
}

fn number(n: f64) -> PbValue {
    PbValue { kind: Some(Kind::NumberValue(n)) }
}

fn object(fields: Vec<(&str, PbValue)>) -> PbValue {
    PbValue { kind: Some(Kind::StructValue(Struct { fields: fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect() })) }
}

fn root(fields: Vec<(&str, PbValue)>) -> Struct {
    Struct { fields: fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect() }
}

#[test]
fn nested_values_become_dotted_keys_in_key_order_with_their_tier() {
    let values = root(vec![
        ("session", object(vec![("model", string("fast")), ("retries", number(3.0))])),
        ("agent", object(vec![("budget", object(vec![("usd", number(1.5))]))])),
    ]);
    let provenance =
        HashMap::from([("agent.budget.usd".to_owned(), 3), ("session.model".to_owned(), 2), ("session.retries".to_owned(), 9)]);
    let config = EffectiveConfig::from_pb(Some(values), &provenance);
    let rows: Vec<_> = config.rows.iter().map(|r| (r.key.as_str(), r.value.as_str(), r.tier)).collect();
    assert_eq!(
        rows,
        [
            ("agent.budget.usd", "1.5", Tier::Workspace),
            ("session.model", "\"fast\"", Tier::Global),
            ("session.retries", "3", Tier::Unknown),
        ]
    );
    assert!(!config.truncated);
}

#[test]
fn lists_and_scalars_print_as_json_and_an_empty_object_makes_no_row() {
    let list =
        PbValue { kind: Some(Kind::ListValue(prost_types::ListValue { values: vec![string("a"), number(2.0), PbValue { kind: None }] })) };
    let values = root(vec![
        ("tags", list),
        ("on", PbValue { kind: Some(Kind::BoolValue(true)) }),
        ("empty", object(vec![])),
        ("nan", number(f64::NAN)),
    ]);
    let config = EffectiveConfig::from_pb(Some(values), &HashMap::new());
    let rows: Vec<_> = config.rows.iter().map(|r| (r.key.as_str(), r.value.as_str())).collect();
    assert_eq!(rows, [("nan", "null"), ("on", "true"), ("tags", "[\"a\",2,null]")]);
}

#[test]
fn no_values_is_no_rows() {
    assert_eq!(EffectiveConfig::from_pb(None, &HashMap::new()), EffectiveConfig::default());
}

#[test]
fn rows_are_capped_and_the_cut_is_reported() {
    let fields: Vec<_> = (0..MAX_ROWS + 10).map(|i| (format!("k{i:05}"), number(1.0))).collect();
    let values = Struct { fields: fields.into_iter().collect() };
    let config = EffectiveConfig::from_pb(Some(values), &HashMap::new());
    assert_eq!(config.rows.len(), MAX_ROWS);
    assert!(config.truncated);
}

#[test]
fn a_deep_tree_stops_flattening_at_the_depth_cap_without_recursing_forever() {
    let mut value = string("leaf");
    for _ in 0..(MAX_DEPTH * 3) {
        value = object(vec![("n", value)]);
    }
    let config = EffectiveConfig::from_pb(Some(root(vec![("n", value)])), &HashMap::new());
    assert_eq!(config.rows.len(), 1);
    assert!(config.truncated);
}

#[test]
fn a_long_value_is_clipped_on_a_character_boundary() {
    let long = "é".repeat(MAX_VALUE_BYTES);
    let config = EffectiveConfig::from_pb(Some(root(vec![("k", string(&long))])), &HashMap::new());
    let value = &config.rows[0].value;
    assert!(value.len() <= MAX_VALUE_BYTES && value.ends_with("..."));
}

#[test]
fn debug_shows_keys_and_tiers_and_no_value() {
    let config = EffectiveConfig::from_pb(Some(root(vec![("api_url", string("https://internal.example/hunter2"))])), &HashMap::new());
    let shown = format!("{config:?} {:?}", config.rows[0]);
    assert!(!shown.contains("hunter2") && !shown.contains("internal"), "{shown}");
    assert!(shown.contains("api_url"));
}

#[test]
fn tiers_have_names() {
    assert_eq!([1, 2, 3, 4, 0, 5].map(|n| Tier::of(n).label()), ["Default", "Global", "Workspace", "Session", "Unknown", "Unknown"]);
}

/// Every value `GetEffectiveConfig` sends, with the key the provenance names it by. The host's own test keeps the list
/// exact, so a new setting is added here and has to match.
const KEYS: &str = include_str!("../testdata/effective_config_keys.tsv");

/// `value` under the dotted `key`, as the host's tree holds it.
fn nested(key: &str, value: PbValue) -> Struct {
    match key.split_once('.') {
        Some((head, tail)) => root(vec![(head, PbValue { kind: Some(Kind::StructValue(nested(tail, value))) })]),
        None => root(vec![(key, value)]),
    }
}

#[test]
fn every_setting_of_the_host_finds_the_tier_the_provenance_names() {
    let mut settings = 0;
    for line in KEYS.lines() {
        let Some((key, named)) = line.split_once('\t') else { panic!("not two columns: {line}") };
        if named == "-" {
            let merged_away = EffectiveConfig::from_pb(Some(nested(key, PbValue { kind: None })), &HashMap::new());
            assert_eq!(merged_away.rows, [], "{key}");
            let left = PbValue { kind: Some(Kind::NullValue(0)) };
            assert_eq!(EffectiveConfig::from_pb(Some(nested(key, left)), &HashMap::new()).rows, [], "{key}");
            continue;
        }
        let config = EffectiveConfig::from_pb(Some(nested(key, number(1.0))), &HashMap::from([(named.to_owned(), 3)]));
        let rows: Vec<_> = config.rows.iter().map(|row| (row.key.as_str(), row.tier)).collect();
        assert_eq!(rows, [(key, Tier::Workspace)], "{key} is not matched to {named}");
        settings += 1;
    }
    assert!(settings > 40, "the list was cut: {settings}");
}

#[test]
fn a_setting_no_tier_named_is_the_default_and_a_map_takes_the_tier_of_its_setting() {
    let provenance = HashMap::from([("host.extra_accounts".to_owned(), 2), ("profiles.Night_Run".to_owned(), 3)]);
    let values = root(vec![
        ("Host", object(vec![("ExtraAccounts", object(vec![("claude", string("a"))])), ("VendorTrace", string("off"))])),
        ("Profiles", object(vec![("Night_Run", object(vec![("Effort", string(""))]))])),
    ]);
    let config = EffectiveConfig::from_pb(Some(values), &provenance);
    let rows: Vec<_> = config.rows.iter().map(|row| (row.key.as_str(), row.tier)).collect();
    assert_eq!(
        rows,
        [("Host.ExtraAccounts.claude", Tier::Global), ("Host.VendorTrace", Tier::Default), ("Profiles.Night_Run.Effort", Tier::Workspace),]
    );
}

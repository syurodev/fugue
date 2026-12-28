//! Tests of the preferences document: what is read, what a write keeps, and when a write is refused.

use super::*;
use crate::pb::host::ErrorDetail;
use crate::sidebar_view::{Recency, SessionOrder, SidebarView};
use crate::HostError;

fn written(prefs: &Preferences, mode: ThemeMode) -> Value {
    serde_json::from_slice(&prefs.with_change(PreferenceChange::Theme(mode)).unwrap()).unwrap()
}

#[test]
fn nothing_stored_reads_as_the_defaults_and_is_writable() {
    for bytes in [&b""[..], b"  \n"] {
        let prefs = Preferences::decode(0, bytes);
        assert_eq!((prefs.theme_mode, prefs.guard, prefs.revision), (ThemeMode::System, Guard::Writable, 0));
    }
    let doc = written(&Preferences::decode(0, b""), ThemeMode::Dark);
    assert_eq!(doc, serde_json::json!({"schema_version": 1, "theme_mode": "dark"}));
}

#[test]
fn a_write_changes_the_theme_and_keeps_every_other_key_as_it_was() {
    let stored = br#"{"schema_version":1,"theme_mode":"light","ui_scale":1.25,"future_key":{"a":[1,2,3]}}"#;
    let prefs = Preferences::decode(7, stored);
    assert_eq!((prefs.theme_mode, prefs.revision), (ThemeMode::Light, 7));
    let doc = written(&prefs, ThemeMode::Dark);
    assert_eq!(doc, serde_json::json!({"schema_version": 1, "theme_mode": "dark", "ui_scale": 1.25, "future_key": {"a": [1, 2, 3]}}));
}

#[test]
fn an_off_step_or_odd_ui_scale_is_not_normalized_on_write() {
    let doc = written(&Preferences::decode(1, br#"{"schema_version":1,"ui_scale":1.07}"#), ThemeMode::Light);
    assert_eq!(doc["ui_scale"], serde_json::json!(1.07));
    let doc = written(&Preferences::decode(1, br#"{"ui_scale":"big"}"#), ThemeMode::Light);
    assert_eq!(doc["ui_scale"], serde_json::json!("big"));
}

#[test]
fn a_missing_schema_is_stamped_and_an_unknown_theme_reads_as_system() {
    let prefs = Preferences::decode(1, br#"{"theme_mode":"sepia"}"#);
    assert_eq!(prefs.theme_mode, ThemeMode::System);
    assert_eq!(written(&prefs, ThemeMode::Light)["schema_version"], serde_json::json!(1));
}

#[test]
fn a_newer_schema_is_shown_as_defaults_and_never_written() {
    let prefs = Preferences::decode(4, br#"{"schema_version":2,"theme_mode":"dark","ui_scale":1.1}"#);
    assert_eq!((prefs.guard, prefs.theme_mode, prefs.revision), (Guard::HigherSchema, ThemeMode::System, 4));
    assert_eq!(prefs.with_change(PreferenceChange::Theme(ThemeMode::Light)), Err(RpcFailure { code: CODE_HIGHER_SCHEMA.into() }));
}

#[test]
fn a_document_that_cannot_be_trusted_is_read_only() {
    let big = vec![b' '; MAX_PREFERENCES_BYTES];
    let over = [br#"{"a":""#.as_slice(), &big, br#""}"#.as_slice()].concat();
    for bytes in [
        &b"not json"[..],
        b"[1,2]",
        b"\"x\"",
        br#"{"schema_version":"1"}"#,
        br#"{"schema_version":-1}"#,
        br#"{"schema_version":1.5}"#,
        &over,
    ] {
        let prefs = Preferences::decode(3, bytes);
        assert_eq!(prefs.guard, Guard::Unreadable, "{}", String::from_utf8_lossy(&bytes[..bytes.len().min(30)]));
        assert_eq!(prefs.with_change(PreferenceChange::Theme(ThemeMode::Dark)), Err(RpcFailure { code: CODE_UNREADABLE.into() }));
    }
}

#[test]
fn a_write_that_would_pass_the_size_cap_is_refused() {
    let filler = "x".repeat(MAX_PREFERENCES_BYTES - 38);
    let stored = format!(r#"{{"schema_version":1,"pad":"{filler}"}}"#);
    let prefs = Preferences::decode(1, stored.as_bytes());
    assert_eq!(prefs.guard, Guard::Writable);
    assert!(prefs.with_change(PreferenceChange::Theme(ThemeMode::Light)).is_err());
}

#[test]
fn debug_prints_no_document_key_or_value() {
    let prefs = Preferences::decode(2, br#"{"schema_version":1,"secret_looking":"hunter2"}"#);
    let shown = format!("{prefs:?}");
    assert!(!shown.contains("hunter2") && !shown.contains("secret_looking"), "{shown}");
}

#[test]
fn the_hosts_conflict_code_becomes_ours_and_other_failures_keep_theirs() {
    let conflict = LinkError::Refused(Box::new(HostError {
        code: "failed_precondition".into(),
        detail: Some(ErrorDetail { code: "appstate.revision_conflict".into(), ..Default::default() }),
    }));
    assert_eq!(put_failure(conflict).code, CODE_CONFLICT);
    assert_eq!(put_failure(LinkError::Unavailable).code, "unavailable");
    let other = LinkError::Refused(Box::new(HostError { code: "invalid_argument".into(), detail: None }));
    assert_eq!(put_failure(other).code, "invalid_argument");
}

#[test]
fn every_theme_name_round_trips() {
    for mode in ThemeMode::ALL {
        assert_eq!(ThemeMode::parse(mode.as_str()), Some(mode));
    }
    assert_eq!(ThemeMode::parse("Dark"), None);
}

#[test]
fn a_stored_document_is_the_one_read_with_the_new_theme_and_revision() {
    let prefs = Preferences::decode(3, br#"{"schema_version":1,"theme_mode":"light","ui_scale":1.1}"#);
    let saved = prefs.saved(PreferenceChange::Theme(ThemeMode::Dark), 4).unwrap();
    assert_eq!((saved.revision, saved.theme_mode, saved.guard), (4, ThemeMode::Dark, Guard::Writable));
    assert_eq!(written(&saved, ThemeMode::Dark)["ui_scale"], serde_json::json!(1.1));
    assert!(Preferences::decode(3, b"[]").saved(PreferenceChange::Theme(ThemeMode::Dark), 4).is_none());
}

#[test]
fn the_preferences_messages_print_their_size_and_no_document() {
    let doc = br#"{"future":"hunter2"}"#.to_vec();
    let shown = [
        format!("{:?}", pb::GetPreferencesResponse { revision: 3, preferences: doc.clone() }),
        format!("{:?}", pb::PutPreferencesRequest { command_id: "c".into(), expected_revision: 3, preferences: doc.clone() }),
    ];
    for text in shown {
        assert!(!text.contains("hunter2") && !text.contains("future"), "{text}");
        assert!(text.contains(&doc.len().to_string()), "{text}");
    }
}

#[test]
fn a_stored_scale_is_snapped_to_a_step_and_a_value_that_is_no_size_is_the_default() {
    for (stored, shown) in
        [("1.25", 1.25), ("1.07", 1.1), ("0.1", 0.8), ("9", 2.0), ("0", 1.0), ("-2", 1.0), (r#""big""#, 1.0), ("null", 1.0)]
    {
        let prefs = Preferences::decode(1, format!(r#"{{"ui_scale":{stored}}}"#).as_bytes());
        assert_eq!(prefs.ui_scale, shown, "{stored}");
    }
    assert_eq!(Preferences::decode(1, b"{}").ui_scale, 1.0);
    assert_eq!(normalize_ui_scale(f64::NAN), 1.0);
}

#[test]
fn zooming_walks_the_steps_and_stops_at_both_ends() {
    let mut scale = DEFAULT_UI_SCALE;
    let up: Vec<f32> = std::iter::from_fn(|| {
        scale = zoom_in(scale);
        Some(scale)
    })
    .take(6)
    .collect();
    assert_eq!(up, [1.1, 1.25, 1.5, 1.75, 2.0, 2.0]);
    assert_eq!((zoom_out(1.0), zoom_out(0.9), zoom_out(0.8)), (0.9, 0.8, 0.8));
}

#[test]
fn a_scale_write_keeps_the_theme_and_unknown_keys_and_stores_the_short_number() {
    let prefs = Preferences::decode(7, br#"{"schema_version":1,"theme_mode":"dark","future_key":[1]}"#);
    let bytes = prefs.with_change(PreferenceChange::UiScale(1.1)).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains(r#""ui_scale":1.1"#) && !String::from_utf8_lossy(&bytes).contains("1.10000"));
    let saved = prefs.saved(PreferenceChange::UiScale(1.1), 8).unwrap();
    assert_eq!((saved.revision, saved.theme_mode, saved.ui_scale), (8, ThemeMode::Dark, 1.1));
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(doc["future_key"], serde_json::json!([1]));
}

#[test]
fn the_sidebars_view_is_two_added_keys_and_unknown_words_are_the_defaults() {
    let prefs = Preferences::decode(3, br#"{"schema_version":1,"theme_mode":"dark","sidebar_sort":"group","future_key":1}"#);
    assert_eq!(prefs.sidebar_view, SidebarView::default());
    let view = SidebarView { order: SessionOrder::Name, recency: Recency::Week };
    let bytes = prefs.with_change(PreferenceChange::SidebarView(view)).unwrap();
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!((&doc["sidebar_sort"], &doc["sidebar_activity"]), (&Value::from("name"), &Value::from("7d")));
    assert_eq!(doc["future_key"], 1);
    let back = Preferences::decode(4, &bytes);
    assert_eq!((back.sidebar_view, back.theme_mode), (view, ThemeMode::Dark));
}

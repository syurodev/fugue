//! The arrival check: what is taken whole, and what is dropped whole.

use super::*;
use crate::pb::uiactions as pb;

pub(crate) fn event() -> pb::UiEvent {
    pb::UiEvent {
        request_id: "req-1".into(),
        session_id: "sess-1".into(),
        session_label: "claude in acme".into(),
        screen: "example.editor".into(),
        title: "Review the draft".into(),
        target: [("id".to_owned(), "42".to_owned())].into_iter().collect(),
        load: pb::UiLoad::Auto.into(),
        expires_at: Some(prost_types::Timestamp { seconds: 100, nanos: 2_000_000 }),
        ..Default::default()
    }
}

fn value(name: &str, kind: pb::UiFieldKind, text: &str) -> pb::UiValue {
    pb::UiValue { name: name.into(), label: "Label".into(), kind: kind.into(), value: text.into(), ..Default::default() }
}

fn list(entries: Vec<Vec<pb::UiValue>>) -> pb::UiValue {
    let entries = entries.into_iter().map(|values| pb::UiEntry { values }).collect();
    pb::UiValue { entries, ..value("items", pb::UiFieldKind::List, "") }
}

fn with_draft(draft: Vec<pb::UiValue>) -> pb::UiEvent {
    pb::UiEvent { draft, ..event() }
}

#[test]
fn a_request_is_read_whole_with_its_draft_and_action() {
    let mut wire = with_draft(vec![
        pb::UiValue { role: pb::UiFieldRole::Endpoint.into(), ..value("address", pb::UiFieldKind::HostName, "db.example.test") },
        pb::UiValue { syntax: "json".into(), ..value("body", pb::UiFieldKind::Multiline, "{}\n") },
        list(vec![vec![value("key", pb::UiFieldKind::Text, "a")]]),
    ]);
    wire.action = Some(pb::UiAction {
        id: "example.send".into(),
        label: "Send".into(),
        effect: pb::UiEffect::Change.into(),
        tells: "The agent learns whether it worked.".into(),
        tells_when_edited: "And that you changed it.".into(),
    });
    wire.opened_by_session = true;
    wire.result_id = "res-1".into();

    let got = check(wire, "ws-1").map_err(str::to_owned);
    let got = got.unwrap();
    assert_eq!((got.workspace_id.as_str(), got.screen.as_str(), got.expires_at_ms), ("ws-1", "example.editor", 100_002));
    assert_eq!((got.load, got.opened_by_session), (AgentLoad::Auto, true));
    assert_eq!(got.target.get("id").map(String::as_str), Some("42"));
    assert_eq!(got.view, None);
    assert_eq!(got.result_id.as_deref(), Some("res-1"));
    assert_eq!(
        got.draft.iter().map(|field| field.kind).collect::<Vec<_>>(),
        [AgentFieldKind::HostName, AgentFieldKind::Multiline, AgentFieldKind::List]
    );
    assert_eq!(got.draft[0].role, AgentFieldRole::Endpoint);
    assert!(matches!(&got.draft[2].value, AgentValue::List(entries) if entries[0][0].name == "key"));
    assert_eq!(got.action.as_ref().map(|action| action.effect), Some(AgentEffect::Change));
}

#[test]
fn a_kind_this_client_does_not_know_drops_the_whole_event() {
    let mut unknown = value("a", pb::UiFieldKind::Text, "x");
    for kind in [0, 11, -1] {
        unknown.kind = kind;
        let draft = vec![value("ok", pb::UiFieldKind::Text, "fine"), unknown.clone()];
        assert!(check(with_draft(draft), "ws").is_err(), "kind {kind}");
    }
    let role = pb::UiValue { role: 9, ..value("a", pb::UiFieldKind::Text, "x") };
    assert!(check(with_draft(vec![role]), "ws").is_err());
    for load in [0, 3] {
        assert!(check(pb::UiEvent { load, ..event() }, "ws").is_err(), "load {load}");
    }
    let action = pb::UiAction { id: "example.send".into(), effect: 7, ..Default::default() };
    assert!(check(pb::UiEvent { action: Some(action), ..event() }, "ws").is_err());
}

#[test]
fn what_must_be_there_must_be_there() {
    for wire in [
        pb::UiEvent { request_id: String::new(), ..event() },
        pb::UiEvent { session_id: String::new(), ..event() },
        pb::UiEvent { screen: String::new(), ..event() },
        pb::UiEvent { expires_at: None, ..event() },
    ] {
        assert!(check(wire, "ws").is_err());
    }
    assert!(check(event(), "").is_err());
}

#[test]
fn long_texts_the_host_took_and_then_normalised_are_not_dropped() {
    // U+0958 is 3 bytes as an agent sends it and 6 as NFC writes it, which is what the host hands on. Two fields of
    // 32 KiB each are within the host's 64 KiB, and arrive as 128 KiB.
    let composed = "\u{915}\u{93c}".repeat((32 << 10) / 3);
    let field = || value("m", pb::UiFieldKind::Multiline, &composed);
    assert!(composed.len() * 2 > 64 << 10);
    assert!(check(with_draft(vec![field(), field()]), "ws").is_ok());
}

#[test]
fn counts_and_lengths_are_capped() {
    let text = |bytes: usize| value("t", pb::UiFieldKind::Text, &"x".repeat(bytes));
    let long = |bytes: usize| value("m", pb::UiFieldKind::Multiline, &"x".repeat(bytes));
    assert!(check(with_draft(vec![text(8 << 10)]), "ws").is_ok());
    assert!(check(with_draft(vec![text((8 << 10) + 1)]), "ws").is_err());
    assert!(check(with_draft(vec![text(8 << 10), text(8 << 10), text(1)]), "ws").is_err(), "the values together");
    assert!(check(with_draft(vec![long(64 << 10)]), "ws").is_ok());
    assert!(check(with_draft(vec![long((64 << 10) + 1)]), "ws").is_err());
    assert!(check(with_draft(vec![long(64 << 10), long(64 << 10)]), "ws").is_ok(), "twice the room: the host counts before NFC");
    assert!(check(with_draft(vec![long(64 << 10), long(64 << 10), long(1)]), "ws").is_err(), "the long texts together");
    assert!(check(with_draft(vec![text(0); 32]), "ws").is_ok());
    assert!(check(with_draft(vec![text(0); 33]), "ws").is_err());
    let attribute = || value("key", pb::UiFieldKind::Text, "v");
    assert!(check(with_draft(vec![list(vec![vec![attribute(); 8]; 100])]), "ws").is_ok());
    assert!(check(with_draft(vec![list(vec![vec![attribute()]; 101])]), "ws").is_err());
    assert!(check(with_draft(vec![list(vec![vec![attribute(); 9]])]), "ws").is_err());
    assert!(check(with_draft(vec![list(vec![vec![list(Vec::new())]])]), "ws").is_err(), "no list in a list");
    assert!(check(with_draft(vec![list(vec![vec![long(1)]])]), "ws").is_err(), "no long text in a list");
    let mixed = pb::UiValue { entries: vec![pb::UiEntry::default()], ..text(1) };
    assert!(check(with_draft(vec![mixed]), "ws").is_err());
    for wire in [
        pb::UiEvent { request_id: "x".repeat(257), ..event() },
        pb::UiEvent { title: "x".repeat(257), ..event() },
        pb::UiEvent { session_label: "x".repeat(257), ..event() },
        pb::UiEvent { screen: "x".repeat(129), ..event() },
        pb::UiEvent { view: "x".repeat(129), ..event() },
        pb::UiEvent { result_id: "x".repeat(257), ..event() },
        pb::UiEvent { target: [("id".to_owned(), "x".repeat((2 << 10) + 1))].into_iter().collect(), ..event() },
        pb::UiEvent { target: (0..33).map(|n| (n.to_string(), String::new())).collect(), ..event() },
        pb::UiEvent { target: (0..32).map(|n| (format!("{n:0>100}"), String::new())).collect(), ..event() },
    ] {
        assert!(check(wire, "ws").is_err());
    }
}

#[test]
fn an_event_over_the_size_of_one_is_dropped_before_anything_is_read() {
    // Every field is within its own cap; only the whole is too large.
    let entry = vec![value(&"n".repeat(128), pb::UiFieldKind::Text, ""); 8];
    let wide = list(vec![entry; 100]);
    let wire = with_draft(vec![wide; 12]);
    assert!(wire.encoded_len() > MAX_EVENT_BYTES);
    assert_eq!(check(wire, "ws"), Err("the event is too large"));
}

#[test]
fn debug_output_holds_no_value() {
    let mut wire = with_draft(vec![value("field-name", pb::UiFieldKind::Text, "marker-value")]);
    wire.title = "marker-title".into();
    wire.target.insert("key".into(), "marker-target".into());
    let got = check(wire, "ws").map_err(str::to_owned).unwrap();
    let shown = format!("{got:?} {:?}", got.draft);
    for held in ["marker", "field-name", "claude in acme"] {
        assert!(!shown.contains(held), "{shown}");
    }
}

#[test]
fn the_vault_stamp_is_read_and_one_of_an_older_host_is_empty() {
    let stamped = pb::UiEvent { vault_incarnation: "one".into(), vault_revision: 7, ..event() };
    assert_eq!(check(stamped, "ws").unwrap().vault, ("one".to_owned(), 7));
    assert_eq!(check(event(), "ws").unwrap().vault, (String::new(), 0));
}

//! Which values are still the agent's, what would change, and when the stored secret must go.

use std::collections::BTreeMap;
use std::rc::Rc;

use fugue_hostlink::{AgentField, AgentFieldKind, AgentFieldRole, AgentLoad, AgentRequest, AgentValue};

use super::*;

use AgentFieldRole::{Endpoint, None as Plain, TrustAnchor};

fn field(name: &str, role: AgentFieldRole, value: &str) -> AgentField {
    let (label, value) = (name.to_uppercase(), AgentValue::Text(value.into()));
    AgentField { name: name.into(), label, kind: AgentFieldKind::Text, role, syntax: String::new(), value }
}

fn request(item: Option<&str>, draft: Vec<AgentField>) -> Rc<AgentRequest> {
    Rc::new(AgentRequest {
        request_id: "r".into(),
        workspace_id: "ws".into(),
        session_id: "sess".into(),
        session_label: "Claude 2".into(),
        screen: "example.editor".into(),
        title: "agent words".into(),
        target: item.map(|item| BTreeMap::from([("id".to_owned(), item.to_owned())])).unwrap_or_default(),
        view: None,
        load: AgentLoad::Auto,
        opened_by_session: false,
        expires_at_ms: 1,
        draft,
        action: None,
        result_id: None,
    })
}

/// A saved item whose saved values are `saved`, filled with `draft`.
fn fill(draft: Vec<AgentField>, saved: &[(&str, &str)]) -> AgentFill {
    let saved: BTreeMap<String, String> = saved.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
    AgentFill::new(request(Some("7"), draft), |name| saved.get(name).map(|value| value.as_str().into()))
}

fn labels(fill: &AgentFill) -> Vec<String> {
    fill.changes().into_iter().map(|change| change.label).collect()
}

#[test]
fn a_field_is_the_agents_until_the_user_changes_it() {
    let mut held = fill(vec![field("name", Plain, "acme")], &[("name", "old")]);
    assert!(held.is_agents("name") && !held.is_agents("other"));
    // Setting the form from the draft is no edit.
    assert!(!held.edited("name", "acme"));
    assert!(held.is_agents("name"));
    assert!(held.edited("name", "acm"), "the mark goes at the first edit");
    assert!(!held.edited("name", "acme"), "and does not come back");
    assert!(!held.is_agents("name"));
    assert!(!held.edited("other", "x"));
}

#[test]
fn only_the_fields_that_differ_are_changes_and_those_that_guard_the_secret_come_first() {
    let draft = vec![
        field("name", Plain, "acme"),
        field("same", Endpoint, "db"),
        field("ca", TrustAnchor, "/new.pem"),
        field("host", Endpoint, "evil"),
        field("note", Plain, "new"),
    ];
    let mut held = fill(draft, &[("name", "old"), ("same", "db"), ("ca", "/old.pem"), ("host", "db.local")]);
    assert_eq!(labels(&held), ["CA", "HOST", "NAME", "NOTE"]);
    let changes = held.changes();
    assert_eq!((changes[1].old.clone(), changes[1].new.clone()), (Some(vec!["db.local".to_owned()]), vec!["evil".to_owned()]));
    assert_eq!((changes[0].endpoint, changes[0].trust_anchor), (false, true));
    assert_eq!((changes[1].endpoint, changes[1].trust_anchor), (true, false));
    assert_eq!(changes[3].old, None, "not known is not the same as empty");
    // What the user took over is no longer the agent's change.
    held.edited("name", "mine");
    assert_eq!(labels(&held), ["CA", "HOST", "NOTE"]);
}

#[test]
fn a_new_item_has_no_changes_and_drops_nothing() {
    let held = AgentFill::new(request(None, vec![field("host", Endpoint, "evil")]), |_| Some("db".into()));
    assert!(held.filled() && !held.saved_item());
    assert!(held.changes().is_empty() && !held.drops_secret(false));
    let opened = AgentFill::new(request(Some("7"), Vec::new()), |_| None);
    assert!(!opened.filled() && !opened.saved_item() && !opened.drops_secret(false));
}

#[test]
fn a_changed_endpoint_drops_the_secret() {
    let held = fill(vec![field("host", Endpoint, "evil")], &[("host", "db")]);
    assert!(held.drops_secret(false));
    assert!(!held.drops_secret(true), "a new secret typed in the same save stays");
}

#[test]
fn a_changed_trust_anchor_drops_the_secret() {
    assert!(fill(vec![field("ca", TrustAnchor, "/new.pem")], &[("ca", "/old.pem")]).drops_secret(false));
}

#[test]
fn a_field_with_no_role_and_an_unchanged_endpoint_drop_nothing() {
    assert!(!fill(vec![field("name", Plain, "new"), field("host", Endpoint, "db")], &[("name", "old"), ("host", "db")]).drops_secret(false));
}

#[test]
fn an_endpoint_whose_saved_value_is_not_known_drops_the_secret_until_it_is() {
    let mut held = fill(vec![field("host", Endpoint, "db")], &[]);
    assert!(held.drops_secret(false));
    held.know_saved("host", "db");
    assert!(!held.drops_secret(false));
    // The value from before the fill stays: a later one cannot say it was always so.
    held.know_saved("host", "other");
    assert!(!held.drops_secret(false));
}

#[test]
fn an_endpoint_edited_back_to_the_saved_value_drops_nothing() {
    let mut held = fill(vec![field("host", Endpoint, "evil")], &[("host", "db")]);
    held.edited("host", "db");
    assert!(!held.drops_secret(false));
}

#[test]
fn an_endpoint_the_user_wrote_drops_nothing_and_the_agents_value_typed_again_does() {
    let mut held = fill(vec![field("host", Endpoint, "evil")], &[("host", "db")]);
    held.edited("host", "mine");
    assert!(!held.drops_secret(false));
    held.edited("host", "evil");
    assert!(!held.is_agents("host"));
    assert!(held.drops_secret(false), "the form holds the agent's endpoint again");
}

fn list(entries: &[&[(&str, AgentFieldRole, &str)]]) -> AgentField {
    let entry = |entry: &&[(&str, AgentFieldRole, &str)]| entry.iter().map(|(name, role, value)| field(name, *role, value)).collect();
    let value = AgentValue::List(entries.iter().map(entry).collect());
    AgentField { kind: AgentFieldKind::List, value, ..field("hops", Plain, "") }
}

fn entries(all: &[&[(&str, &str)]]) -> FieldValue {
    let entry = |entry: &&[(&str, &str)]| entry.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
    FieldValue::List(all.iter().map(entry).collect())
}

#[test]
fn a_list_is_one_field_and_guards_the_secret_by_its_attributes() {
    let draft = vec![list(&[&[("port", Plain, "22"), ("host", Endpoint, "evil")], &[]])];
    let saved = entries(&[&[("host", "db"), ("port", "22")], &[]]);
    let mut held = AgentFill::new(request(Some("7"), draft.clone()), |_| Some(saved.clone()));
    assert!(held.drops_secret(false));
    let changes = held.changes();
    assert!(changes[0].endpoint);
    // A line for each attribute, so that a long value hides none of the others.
    assert_eq!(changes[0].new, ["1. PORT: 22", "1. HOST: evil", "2. (no values)"]);
    assert_eq!(changes[0].old.clone().unwrap(), ["1. HOST: db", "1. PORT: 22", "2. (no values)"]);
    assert!(held.edited("hops", saved.clone()));
    assert!(!held.drops_secret(false) && held.changes().is_empty());
    // The order of the attributes of an entry says nothing.
    let same = entries(&[&[("host", "evil"), ("port", "22")], &[]]);
    assert!(!AgentFill::new(request(Some("7"), draft), |_| Some(same.clone())).drops_secret(false));
}

#[test]
fn nothing_of_a_value_is_in_debug() {
    let held = fill(vec![field("host", Endpoint, "evil.example")], &[("host", "db.secret-name")]);
    let printed = format!("{held:?} {:?}", FieldValue::from("evil.example"));
    for value in ["evil", "secret-name", "agent words", "Claude 2", "HOST"] {
        assert!(!printed.contains(value), "{printed}");
    }
}

//! Which values are still the agent's, what would change, and when a stored secret must go.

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

/// A form that holds these values, and says nothing of any other field.
fn form<'a>(values: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<FieldValue> + 'a {
    move |name| values.iter().find(|(field, _)| *field == name).map(|(_, value)| (*value).into())
}

/// As the agent sent it.
fn as_sent(_: &str) -> Option<FieldValue> {
    None
}

fn labels(changes: &Changes) -> Vec<&str> {
    changes.rows.iter().map(|change| change.label.as_str()).collect()
}

#[test]
fn a_field_is_the_agents_until_the_user_changes_it() {
    let mut held = fill(vec![field("name", Plain, " Acme ")], &[("name", "old")]);
    held.applied(form(&[("name", "acme")]));
    assert!(held.is_agents("name") && !held.is_agents("other"));
    // Reporting what the form was filled with is no edit, also when it is not what the agent sent.
    assert!(!held.edited("name", "acme"));
    assert!(held.is_agents("name"));
    assert!(held.edited("name", "acm"), "the mark goes at the first edit");
    assert!(!held.edited("name", "acme"), "and does not come back");
    assert!(!held.is_agents("name"));
    assert!(!held.edited("other", "x"));
}

#[test]
fn only_the_fields_that_differ_are_changes_trust_first_then_where_the_secret_goes() {
    let draft = vec![
        field("name", Plain, "acme"),
        field("same", Endpoint, "db"),
        field("host", Endpoint, "evil"),
        field("ca", TrustAnchor, "/new.pem"),
        field("note", Plain, "new"),
    ];
    let held = fill(draft, &[("name", "old"), ("same", "db"), ("ca", "/old.pem"), ("host", "db.local")]);
    let changes = held.changes(as_sent, 10);
    assert_eq!((labels(&changes), changes.total), (vec!["CA", "HOST", "NAME", "NOTE"], 4));
    let host = &changes.rows[1];
    assert_eq!((host.old.clone(), host.new.clone()), (Some(vec!["db.local".to_owned()]), vec!["evil".to_owned()]));
    assert_eq!((changes.rows[0].endpoint, changes.rows[0].trust_anchor), (false, true));
    assert_eq!((host.endpoint, host.trust_anchor), (true, false));
    assert_eq!(changes.rows[3].old, None, "not known is not the same as empty");
    // The rows are bounded and the count is not.
    let short = held.changes(as_sent, 1);
    assert_eq!((labels(&short), short.total), (vec!["CA"], 4));
    assert!(held.changes(as_sent, 0).rows.is_empty());
    // What the form holds instead is no longer the agent's change, once the module said what it filled.
    let mut told = held.clone();
    told.applied(form(&[("name", "acme")]));
    assert_eq!(labels(&told.changes(form(&[("name", "mine")]), 10)), ["CA", "HOST", "NOTE"]);
}

#[test]
fn a_new_item_and_a_place_have_no_changes_and_drop_nothing() {
    let new = AgentFill::new(request(None, vec![field("host", Endpoint, "evil")]), |_| Some("db".into()));
    assert!(new.filled() && !new.saved_item());
    assert!(new.changes(as_sent, 10).total == 0 && !new.drops_secret(as_sent, false));
    let opened = AgentFill::new(request(Some("7"), Vec::new()), |_| None);
    assert!(!opened.filled() && !opened.saved_item() && !opened.drops_secret(as_sent, false));
    let place = fill(vec![field("host", Endpoint, "evil")], &[("host", "db")]).at_place();
    assert!(place.is_at_place() && place.filled() && !place.saved_item());
    assert!(place.changes(as_sent, 10).total == 0 && !place.drops_secret(as_sent, false));
}

#[test]
fn a_changed_endpoint_or_trust_anchor_drops_the_secret_unless_a_new_one_was_typed() {
    let held = fill(vec![field("host", Endpoint, "evil")], &[("host", "db")]);
    assert!(held.drops_secret(as_sent, false));
    assert!(!held.drops_secret(as_sent, true), "a new secret typed in the same save stays");
    assert!(held.moves_secret(as_sent));
    assert!(fill(vec![field("ca", TrustAnchor, "/new.pem")], &[("ca", "/old.pem")]).drops_secret(as_sent, false));
}

#[test]
fn a_field_with_no_role_and_an_unchanged_endpoint_drop_nothing() {
    let held = fill(vec![field("name", Plain, "new"), field("host", Endpoint, "db")], &[("name", "old"), ("host", "db")]);
    assert!(!held.drops_secret(as_sent, false));
}

#[test]
fn an_unknown_saved_value_counts_as_different_and_a_newer_read_replaces_the_old_one() {
    let mut held = fill(vec![field("host", Endpoint, "db")], &[]);
    assert!(held.drops_secret(as_sent, false));
    held.know_saved("host", "db");
    assert!(!held.drops_secret(as_sent, false));
    held.know_saved("host", "other");
    assert!(held.drops_secret(as_sent, false), "the saved record has another host now");
}

/// A host the form trims and writes in lower case, and a port that it fills in.
#[test]
fn the_form_is_compared_in_the_shape_it_holds() {
    let draft = vec![field("host", Endpoint, " DB.Acme.TEST "), field("port", Endpoint, "")];
    let mut held = fill(draft.clone(), &[("host", "db.acme.test"), ("port", "5432")]);
    let normal: &[(&str, &str)] = &[("host", "db.acme.test"), ("port", "5432")];
    held.applied(form(normal));
    assert!(!held.drops_secret(form(normal), false) && held.changes(form(normal), 10).total == 0);
    // Without being told, what the form holds is still compared with the saved value.
    let silent = fill(draft, &[("host", "db.acme.test"), ("port", "5432")]);
    assert!(!silent.drops_secret(form(normal), false));
}

#[test]
fn the_secret_goes_by_what_the_form_holds_however_the_change_was_reported() {
    let saved = [("host", "db")];
    let mut told = fill(vec![field("host", Endpoint, "Evil")], &saved);
    told.applied(form(&[("host", "evil")]));
    assert!(told.drops_secret(form(&[("host", "evil")]), false));
    // Edited back to the saved value.
    assert!(!told.drops_secret(form(&[("host", "db")]), false));
    // The user's own.
    assert!(!told.drops_secret(form(&[("host", "mine")]), false));
    // Changed and typed back: no report of it changes the judgement.
    told.edited("host", "evi");
    told.edited("host", "evil");
    assert!(told.drops_secret(form(&[("host", "evil")]), false) && !told.is_agents("host"));
    // As the agent sent it, typed by hand.
    assert!(told.drops_secret(form(&[("host", "Evil")]), false));
}

#[test]
fn a_module_that_reports_every_field_or_none_still_drops_the_secret() {
    let draft = vec![field("name", Plain, "x"), field("host", Endpoint, "evil")];
    let holds: &[(&str, &str)] = &[("name", "x"), ("host", "evil")];
    let mut all = fill(draft.clone(), &[("name", "n"), ("host", "db")]);
    all.applied(form(holds));
    for _ in 0..2 {
        all.edited("name", "x");
        all.edited("host", "evil");
        all.applied(form(holds));
    }
    assert!(all.is_agents("host") && all.drops_secret(form(holds), false));
    let none = fill(draft, &[("name", "n"), ("host", "db")]);
    assert!(none.drops_secret(form(holds), false));
    // One that never said what the form held cannot show a value to be the user's: any other than the saved one drops.
    assert!(none.drops_secret(form(&[("host", "mine")]), false));
    assert!(!none.drops_secret(form(&[("host", "db")]), false));
}

#[test]
fn a_derived_field_is_listed_marked_and_guards_the_secret() {
    let mut held = fill(vec![field("name", Plain, "x")], &[("name", "x")]);
    held.derive("mode", "Mode", Endpoint, "plain");
    assert!(held.is_agents("mode") && held.drops_secret(form(&[("mode", "plain")]), false), "not known yet");
    held.know_saved("mode", "plain");
    assert!(!held.drops_secret(form(&[("mode", "plain")]), false));
    held.know_saved("mode", "tls");
    let changes = held.changes(form(&[("mode", "plain")]), 10);
    assert_eq!((labels(&changes), changes.rows[0].new.clone()), (vec!["Mode"], vec!["plain".to_owned()]));
    // Worked out again: the saved value stays.
    held.derive("mode", "Mode", Endpoint, "tls");
    assert_eq!(held.changes(form(&[("mode", "tls")]), 10).total, 0);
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
    let draft = vec![list(&[&[("port", Plain, "22"), ("host", Endpoint, "evil")]])];
    let saved = entries(&[&[("host", "db"), ("port", "22")]]);
    let held = AgentFill::new(request(Some("7"), draft.clone()), |_| Some(saved.clone()));
    assert!(held.drops_secret(as_sent, false));
    let changes = held.changes(as_sent, 10);
    assert!(changes.rows[0].endpoint);
    // A line for each attribute, so that a long value hides none of the others.
    assert_eq!(changes.rows[0].new, ["1. PORT: 22", "1. HOST: evil"]);
    assert_eq!(changes.rows[0].old.clone().unwrap(), ["1. HOST: db", "1. PORT: 22"]);
    assert!(!held.drops_secret(|_| Some(saved.clone()), false) && held.changes(|_| Some(saved.clone()), 10).total == 0);
    // The order of the attributes of an entry says nothing.
    let same = entries(&[&[("host", "evil"), ("port", "22")]]);
    assert!(!AgentFill::new(request(Some("7"), draft), |_| Some(same.clone())).drops_secret(as_sent, false));
}

#[test]
fn a_list_that_is_emptied_or_leaves_out_what_decided_drops_the_secret() {
    let saved = entries(&[&[("host", "db"), ("port", "22")]]);
    for draft in [list(&[]), list(&[&[("port", Plain, "22")]])] {
        let held = AgentFill::new(request(Some("7"), vec![draft]), |_| Some(saved.clone()));
        assert!(held.drops_secret(as_sent, false));
        assert!(held.changes(as_sent, 10).rows[0].endpoint);
    }
    // One that only trusts says so and drops as well.
    let held = AgentFill::new(request(Some("7"), vec![list(&[&[("ca", TrustAnchor, "/new.pem")]])]), |_| Some(entries(&[])));
    let change = &held.changes(as_sent, 10).rows[0];
    assert_eq!((change.endpoint, change.trust_anchor), (false, true));
    assert!(held.drops_secret(as_sent, false));
}

#[test]
fn nothing_of_a_value_is_in_debug() {
    let held = fill(vec![field("host", Endpoint, "evil.example")], &[("host", "db.secret-name")]);
    let printed = format!("{held:?} {:?}", FieldValue::from("evil.example"));
    for value in ["evil", "secret-name", "agent words", "Claude 2", "HOST"] {
        assert!(!printed.contains(value), "{printed}");
    }
}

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
        vault: Default::default(),
    })
}

/// A page: its fill, and the saved record as it is read now.
struct Page {
    fill: AgentFill,
    saved: BTreeMap<String, FieldValue>,
}

impl Page {
    fn drops(&self, holds: impl Fn(&str) -> Option<FieldValue>) -> bool {
        self.fill.drops_secret(false, holds, |name| self.saved.get(name).cloned())
    }

    fn changes(&self, holds: impl Fn(&str) -> Option<FieldValue>, rows: usize) -> Changes {
        self.fill.changes(holds, |name| self.saved.get(name).cloned(), rows)
    }

    fn know(&mut self, name: &str, value: impl Into<FieldValue>) {
        self.saved.insert(name.to_owned(), value.into());
    }
}

/// A saved item whose saved values are `saved`, filled with `draft`.
fn fill(draft: Vec<AgentField>, saved: &[(&str, &str)]) -> Page {
    let saved = saved.iter().map(|(name, value)| ((*name).to_owned(), (*value).into())).collect();
    Page { fill: AgentFill::new(request(Some("7"), draft), false), saved }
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
    let mut held = fill(vec![field("name", Plain, "Acme")], &[("name", "old")]).fill;
    assert!(held.is_agents("name") && !held.is_agents("other"));
    assert!(held.edited("name"), "the mark goes at the first edit");
    assert!(!held.edited("name") && !held.is_agents("name"), "and does not come back");
    assert!(!held.edited("other"));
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
    assert_eq!((host.endpoint, host.unsure, host.trust_anchor), (true, false, false));
    assert_eq!(changes.rows[3].old, None, "not known is not the same as empty");
    // The rows are bounded and the count is not.
    let short = held.changes(as_sent, 1);
    assert_eq!((labels(&short), short.total), (vec!["CA"], 4));
    assert!(held.changes(as_sent, 0).rows.is_empty());
    // What the form holds is what a save would write.
    assert_eq!(labels(&held.changes(form(&[("name", "old"), ("host", "mine")]), 10)), ["CA", "HOST", "NOTE"]);
}

#[test]
fn a_new_item_has_no_changes_and_drops_nothing() {
    let new = AgentFill::new(request(None, vec![field("host", Endpoint, "evil")]), false);
    let saved = |_: &str| Some(FieldValue::from("db"));
    assert!(new.filled() && !new.saved_item());
    assert!(new.changes(as_sent, saved, 10).total == 0 && !new.drops_secret(false, as_sent, saved));
    let opened = AgentFill::new(request(Some("7"), Vec::new()), false);
    assert!(!opened.filled() && !opened.saved_item() && !opened.drops_secret(false, as_sent, |_| None));
}

#[test]
fn a_place_has_no_changes_and_still_drops_the_secret_by_its_deciding_fields() {
    let place = AgentFill::new(request(Some("7"), vec![field("host", Endpoint, "evil")]), true);
    let saved = |_: &str| Some(FieldValue::from("db"));
    assert!(place.is_at_place() && place.filled() && !place.saved_item());
    assert!(place.changes(as_sent, saved, 10).total == 0 && place.moved(as_sent, saved) == ["HOST"]);
    assert!(!place.drops_secret(false, form(&[("host", "db")]), saved));
    assert!(!place.drops_secret(true, as_sent, saved), "a new one is typed");
}

#[test]
fn a_deciding_field_that_differs_drops_the_secret_whoever_typed_it() {
    let mut held = fill(vec![field("host", Endpoint, "Evil")], &[("host", "db")]);
    assert!(held.drops(as_sent));
    assert!(held.drops(form(&[("host", "evil")])), "as the form writes it");
    held.fill.edited("host");
    assert!(held.drops(form(&[("host", "mine")])), "the user's own");
    assert!(!held.drops(form(&[("host", "db")])), "the saved value, typed back");
    let ca = fill(vec![field("ca", TrustAnchor, "/new.pem")], &[("ca", "/old.pem")]);
    assert!(ca.drops(as_sent));
}

#[test]
fn a_field_with_no_role_and_an_unchanged_endpoint_drop_nothing() {
    let held = fill(vec![field("name", Plain, "new"), field("host", Endpoint, "db")], &[("name", "old"), ("host", "db")]);
    assert!(!held.drops(as_sent));
}

#[test]
fn an_unknown_saved_value_counts_as_different_and_the_newest_read_counts() {
    let mut held = fill(vec![field("host", Endpoint, "db")], &[]);
    assert!(held.drops(as_sent));
    held.know("host", "db");
    assert!(!held.drops(as_sent));
    held.know("host", "other");
    assert!(held.drops(as_sent), "the saved record has another host now");
}

#[test]
fn a_derived_field_is_listed_marked_and_guards_the_secret() {
    let mut held = fill(vec![field("name", Plain, "x")], &[("name", "x")]);
    held.fill.derive("mode", "Mode", Endpoint, "plain");
    assert!(held.fill.is_agents("mode") && held.drops(as_sent), "not known yet");
    held.know("mode", "plain");
    assert!(!held.drops(as_sent));
    held.know("mode", "tls");
    let changes = held.changes(as_sent, 10);
    assert_eq!((labels(&changes), changes.rows[0].new.clone()), (vec!["Mode"], vec!["plain".to_owned()]));
}

#[test]
fn a_field_derived_over_one_of_the_draft_keeps_the_stronger_role() {
    let draft = vec![field("host", Endpoint, "evil"), field("ca", TrustAnchor, "/new.pem"), list(&[])];
    let mut held = fill(draft, &[]);
    for name in ["host", "ca", "hops"] {
        held.fill.derive(name, name, Plain, "x");
    }
    let changes = held.changes(as_sent, 10);
    let roles: Vec<_> = changes.rows.iter().map(|row| (row.label.as_str(), row.endpoint, row.trust_anchor)).collect();
    assert_eq!(roles, [("ca", false, true), ("host", true, false), ("hops", true, false)]);
}

#[test]
fn a_refusal_that_comes_later_is_kept_with_the_fill() {
    let mut held = fill(vec![field("host", Endpoint, "evil")], &[("host", "db")]);
    assert!(!held.fill.is_refused());
    held.fill.refuse();
    assert!(held.fill.is_refused() && held.drops(as_sent), "a refusal lifts no guard");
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
    let mut held = fill(draft.clone(), &[]);
    held.know("hops", saved.clone());
    assert!(held.drops(as_sent));
    let changes = held.changes(as_sent, 10);
    assert!(changes.rows[0].endpoint && !changes.rows[0].unsure);
    // A line for each attribute, so that a long value hides none of the others, and what decides first.
    assert_eq!(changes.rows[0].new, ["1. HOST: evil", "1. PORT: 22"]);
    assert_eq!(changes.rows[0].old.clone().unwrap(), ["1. HOST: db", "1. PORT: 22"]);
    assert!(!held.drops(|_| Some(saved.clone())) && held.changes(|_| Some(saved.clone()), 10).total == 0);
    // The order of the attributes of an entry says nothing.
    let mut same = fill(draft, &[]);
    same.know("hops", entries(&[&[("host", "evil"), ("port", "22")]]));
    assert!(!same.drops(as_sent));
}

/// The frames say a caption once over the rows under it, so those rows must stand together.
#[test]
fn lists_that_only_may_move_the_secret_stand_after_the_fields_that_do() {
    let may = list(&[&[("host", Plain, "evil")]]);
    let page = fill(vec![may, field("note", Plain, "x"), field("port", Endpoint, "22"), field("ca", TrustAnchor, "/tmp/ca")], &[]);
    assert_eq!(labels(&page.changes(as_sent, 10)), ["CA", "PORT", "HOPS", "NOTE"]);
}

#[test]
fn a_list_whose_roles_nobody_said_drops_the_secret_and_says_only_that_it_may_move_it() {
    let saved = entries(&[&[("host", "db"), ("port", "22")]]);
    for draft in [list(&[]), list(&[&[("port", Plain, "22")]])] {
        let mut held = fill(vec![draft], &[]);
        held.know("hops", saved.clone());
        assert!(held.drops(as_sent));
        let change = &held.changes(as_sent, 10).rows[0];
        assert_eq!((change.endpoint, change.unsure, change.trust_anchor), (true, true, false));
    }
    // One that only trusts says so and drops as well.
    let mut held = fill(vec![list(&[&[("ca", TrustAnchor, "/new.pem")]])], &[]);
    held.know("hops", entries(&[]));
    let change = &held.changes(as_sent, 10).rows[0];
    assert_eq!((change.endpoint, change.unsure, change.trust_anchor), (false, false, true));
    assert!(held.drops(as_sent));
}

#[test]
fn a_value_is_written_as_spelled_and_a_letter_of_another_script_is_said_in_words() {
    let draft = vec![field("host", Endpoint, "db.\u{430}cme.test"), field("name", Plain, "kh\u{e1}ch_h\u{e0}ng")];
    let changes = fill(draft, &[("host", "db.\u{e9}cme.test"), ("name", "khach_hang")]).changes(as_sent, 10);
    assert_eq!(changes.rows[0].new, ["db.\u{430}cme.test"]);
    assert_eq!(changes.rows[0].notes, ["Contains the Cyrillic letter \"\u{430}\" (U+0430)"]);
    assert_eq!(changes.rows[1].new, ["kh\u{e1}ch_h\u{e0}ng"]);
    assert!(changes.rows[1].notes.is_empty(), "accents are not another script");
}

#[test]
fn nothing_of_a_value_is_in_debug() {
    let held = fill(vec![field("host", Endpoint, "evil.example")], &[("host", "db.secret-name")]);
    let printed = format!("{:?} {:?}", held.fill, FieldValue::from("evil.example"));
    for value in ["evil", "secret-name", "agent words", "Claude 2", "HOST"] {
        assert!(!printed.contains(value), "{printed}");
    }
}

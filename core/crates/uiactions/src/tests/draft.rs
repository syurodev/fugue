//! The values of a prefill: names, sizes, kinds, a known secret and the module's own rules.

use super::*;
use crate::{MAX_DRAFT_FIELDS, MAX_ENTRIES};

const SECRET: &str = "424242";

fn fill(fixture: &Fixture, screen: &str, session: &str, values: &[(&str, Value)]) -> Result<Status, Refusal> {
    run(fixture.service.prefill(session, screen, Target::default(), draft(values)))
}

/// A refusal of a fresh session, so that no case meets the rate limit of another.
fn refusal(screen: &str, values: &[(&str, Value)]) -> (Code, String) {
    why(fill(&fixture(), screen, "s1", values))
}

fn editor(name: &str, value: Value) -> (Code, String) {
    refusal("example.editor", &[(name, value)])
}

fn bundle(name: &str, value: Value) -> (Code, String) {
    refusal("sample.bundle", &[(name, value)])
}

/// The draft as it was delivered.
fn delivered(screen: &str, values: &[(&str, Value)]) -> Vec<(&'static str, Value)> {
    let f = fixture();
    fill(&f, screen, "s1", values).unwrap();
    let events = lock(&f.host.events);
    events[0].draft.iter().map(|filled| (filled.field.name, filled.value.clone())).collect()
}

#[test]
fn the_app_gets_typed_values_with_their_fields_in_the_order_of_the_screen() {
    let got = delivered(
        "example.editor",
        &[
            ("notes", text("one\r\ntwo\tthree")),
            ("enabled", text("true")),
            ("count", text("-5")),
            ("title", text("cafe\u{301}")),
            ("parent", text("root")),
        ],
    );
    let want = [
        ("title", text("caf\u{e9}")),
        ("count", Value::Int(-5)),
        ("enabled", Value::Bool(true)),
        ("parent", text("root")),
        ("notes", text("one\ntwo\tthree")),
    ];
    assert_eq!(got, want);
    let entry = entries(&[("port", Value::Int(22)), ("token", text("stored-one"))]);
    let got = delivered("sample.bundle", &[("entries", entry.clone()), ("access_token", text("stored-one"))]);
    assert_eq!(got, [("access_token", text("stored-one")), ("entries", entry)]);
    let f = fixture();
    fill(&f, "sample.bundle", "s1", &[("access_token", text("stored-one"))]).unwrap();
    assert_eq!(lock(&f.host.events)[0].draft[0].field.role, Role::Endpoint);
}

#[test]
fn uia_e02_a_field_an_agent_may_not_fill_is_refused_for_what_it_is() {
    assert_eq!(editor("none", text("a")), (Code::UnknownField, String::new()));
    // What the user alone fills is a registered name, so the refusal gives it.
    assert_eq!(editor("code", text("a")), (Code::UserOnlyField, "code".to_string()));
    assert_eq!(editor("passphrase", text("a")), (Code::SecretField, "passphrase".to_string()));
    assert_eq!(editor("api_key", text("a")), (Code::SecretField, String::new()));
    assert_eq!(bundle("password", text("a")), (Code::SecretField, String::new()));
}

#[test]
fn uia_e03_one_bad_field_refuses_the_whole_draft() {
    let f = fixture();
    let outcome = fill(&f, "example.editor", "s1", &[("title", text("good")), ("count", text("many"))]);
    assert_eq!(why(outcome), (Code::InvalidValue, "count".to_string()));
    assert!(lock(&f.host.events).is_empty());
    assert!(lock(&f.host.marks).is_empty());
}

#[test]
fn uia_e02_a_known_secret_is_refused_in_every_kind_of_field() {
    let cases: [(&str, Value); 7] = [
        ("title", text("a 424242 b")),
        ("address", text("h424242.example")),
        ("count", Value::Int(424_242)),
        ("file", text("/tmp/424242")),
        ("parent", text("424242")),
        ("notes", text("line\n424242")),
        ("mode", text("beta")),
    ];
    for (name, value) in cases {
        let f = fixture();
        *lock(&f.host.known) = vec![SECRET.to_string(), "beta".to_string()];
        assert_eq!(why(fill(&f, "example.editor", "s1", &[(name, value)])), (Code::SecretField, name.to_string()));
        assert!(lock(&f.host.events).is_empty(), "{name}");
    }
    for (name, value, field) in [
        ("access_token", text("v-424242"), "access_token"),
        ("entries", entries(&[("label", text("424242"))]), "entries.label"),
        ("entries", entries(&[("port", Value::Int(4242)), ("token", text("424242"))]), "entries.token"),
    ] {
        let f = fixture();
        *lock(&f.host.known) = vec![SECRET.to_string()];
        assert_eq!(why(fill(&f, "sample.bundle", "s1", &[(name, value)])), (Code::SecretField, field.to_string()));
        assert!(lock(&f.host.events).is_empty(), "{name}");
    }
}

#[test]
fn uia_e02_a_secret_is_found_as_sent_and_as_normalised() {
    // The stored value is one form; the agent sends the other, or the same.
    for (stored, sent) in [("caf\u{e9}-key", "cafe\u{301}-key"), ("cafe\u{301}-key", "cafe\u{301}-key")] {
        let f = fixture();
        *lock(&f.host.known) = vec![stored.to_string()];
        assert_eq!(why(fill(&f, "example.editor", "s1", &[("title", text(sent))])).0, Code::SecretField, "{stored:?}");
    }
}

#[test]
fn uia_e17_nothing_passes_when_the_secret_check_cannot_be_made() {
    let f = fixture();
    *lock(&f.host.unready) = true;
    assert!(matches!(fill(&f, "example.editor", "s1", &[("title", text("a"))]), Err(Refusal::Failed(_))));
    assert!(lock(&f.host.events).is_empty());
}

#[test]
fn each_kind_takes_its_own_values_only() {
    let cases: &[(&str, Value)] = &[
        ("title", text("two\nlines")),
        ("title", text("tab\there")),
        ("title", text("bidi\u{2066}")),
        ("title", Value::Int(1)),
        ("title", Value::Other),
        // A Cyrillic letter that looks like a Latin one, and one that normalises to ASCII.
        ("address", text("ex\u{430}mple.test")),
        ("address", text("\u{212a}.test")),
        ("count", text("+1")),
        ("count", text("1.0")),
        ("count", text(" 1")),
        ("count", Value::Int(-6)),
        ("count", Value::Int(1_000_000)),
        ("mode", text("Alpha")),
        ("enabled", text("yes")),
        ("file", text("")),
        ("parent", text("")),
        ("notes", text("lone\rreturn")),
        ("notes", text("bidi\u{202e}")),
        ("notes", text("null\0")),
    ];
    for (name, value) in cases {
        assert_eq!(editor(name, value.clone()), (Code::InvalidValue, name.to_string()), "{name} {:?}", value.as_text());
    }
}

#[test]
fn uia_e27_a_list_and_a_stored_name_keep_their_rules() {
    assert_eq!(bundle("entries", text("a")), (Code::InvalidValue, "entries".to_string()));
    assert_eq!(bundle("entries", Value::List(vec![BTreeMap::new(); MAX_ENTRIES + 1])), (Code::TooLarge, "entries".to_string()));
    // The refusal names the list, never the attribute an agent made up.
    assert_eq!(bundle("entries", entries(&[("made-up", text("a"))])), (Code::UnknownField, "entries".to_string()));
    assert_eq!(bundle("entries", entries(&[("password", text("a"))])), (Code::SecretField, "entries".to_string()));
    assert_eq!(bundle("entries", entries(&[("port", Value::Int(0))])), (Code::InvalidValue, "entries.port".to_string()));
    assert_eq!(bundle("entries", entries(&[("label", text(&"a".repeat(21)))])), (Code::TooLarge, "entries.label".to_string()));
    assert_eq!(bundle("access_token", text("stored-two")), (Code::InvalidValue, "access_token".to_string()));
    assert_eq!(bundle("entries", entries(&[("token", text("stored-two"))])), (Code::InvalidValue, "entries.token".to_string()));
    // A list has a room of its own, which its entries share.
    let label = |len: usize| -> (String, Value) { ("label".to_string(), text(&"a".repeat(len))) };
    let short = Value::List(vec![[label(6)].into(), [label(5)].into()]);
    assert_eq!(bundle("short", short), (Code::TooLarge, "short".to_string()));
    assert_eq!(delivered("sample.bundle", &[("short", Value::List(vec![[label(5)].into(), [label(5)].into()]))]).len(), 1);
    // The name is visible in one workspace only.
    let f = fixture();
    let outcome = fill(&f, "sample.bundle", "w2-s", &[("access_token", text("stored-one"))]);
    assert_eq!(why(outcome), (Code::InvalidValue, "access_token".to_string()));
}

#[test]
fn a_draft_has_its_limits() {
    let many: Vec<String> = (0..=MAX_DRAFT_FIELDS).map(|index| format!("f{index}")).collect();
    let many: Vec<(&str, Value)> = many.iter().map(|name| (name.as_str(), text("a"))).collect();
    assert_eq!(refusal("example.editor", &many).0, Code::TooLarge);
    assert_eq!(editor("title", text(&"a".repeat(101))), (Code::TooLarge, "title".to_string()));
    assert_eq!(bundle("name", text(&"a".repeat(1025))), (Code::TooLarge, "name".to_string()));
    // Long text has a room of its own beside the room of the rest.
    let long = "a".repeat(60 << 10);
    let got = delivered("example.editor", &[("notes", text(&long)), ("title", text("a"))]);
    assert_eq!(got.len(), 2);
    assert_eq!(editor("notes", text(&"a".repeat((64 << 10) + 1))), (Code::TooLarge, String::new()));
    // Nine entries of a kilobyte of text each are past the room of the rest.
    let entry: BTreeMap<String, Value> = [("address".to_string(), text(&"a".repeat(1000)))].into();
    assert_eq!(bundle("entries", Value::List(vec![entry; 9])), (Code::TooLarge, String::new()));
}

#[test]
fn uia_e05_the_module_judges_the_draft_by_its_own_rules() {
    assert_eq!(editor("title", text("bad")), (Code::InvalidValue, "title".to_string()));
    assert_eq!(editor("title", text("whole")), (Code::InvalidValue, String::new()));
    assert_eq!(editor("parent", text("leaf")), (Code::InvalidValue, "parent".to_string()));
    assert!(matches!(fill(&fixture(), "example.editor", "s1", &[("title", text("boom"))]), Err(Refusal::Failed(_))));
    // It is given what is saved under the target.
    assert_eq!(editor("title", text("same")), (Code::InvalidValue, "title".to_string()));
    let f = fixture();
    run(f.service.prefill("s1", "example.editor", item("a", "1"), draft(&[("title", text("same"))]))).unwrap();
}

#[test]
fn a_value_is_never_printed() {
    let values = [text("the-value"), Value::Int(4242), entries(&[("label", text("the-value"))])];
    let printed = format!("{values:?}");
    assert!(!printed.contains("the-value") && !printed.contains("4242"), "{printed}");
}

#[test]
fn a_text_is_checked_once_and_a_stored_name_looked_up_once() {
    let f = fixture();
    let named = || -> BTreeMap<String, Value> { [("token".to_string(), text("stored-one"))].into() };
    let values = [("access_token", text("stored-one")), ("entries", Value::List(vec![named(), named()]))];
    fill(&f, "sample.bundle", "s1", &values).unwrap();
    assert_eq!(*lock(&f.host.looked_up), ["stored-one"]);
    // One question for each value: none of them changes when normalised.
    assert_eq!(lock(&f.host.asked).len(), 3);
}

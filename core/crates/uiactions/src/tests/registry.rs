//! A module registers whole or not at all.

use std::sync::Arc;

use crate::{
    Action, Field, FieldLife, Kind, Registry, Screen, UiModule, DEFAULT_FIELD_BYTES, MAX_DRAFT_BYTES, MAX_DRAFT_FIELDS, MAX_MULTILINE_BYTES,
};

struct Made(&'static str, Vec<Screen>);

impl UiModule for Made {
    fn id(&self) -> &'static str {
        self.0
    }

    fn screens(&self) -> Vec<Screen> {
        self.1.clone()
    }
}

fn screen() -> Screen {
    Screen::new("example.good", "Good")
}

fn bad() -> Screen {
    Screen::new("example.bad", "Bad")
}

fn with(field: Field) -> Screen {
    bad().field(field)
}

fn field(name: &'static str, kind: Kind) -> Field {
    Field::new(name, "Label", kind)
}

fn list(attributes: Vec<Field>) -> Screen {
    with(field("items", Kind::List(attributes)))
}

#[test]
fn one_bad_screen_registers_nothing_of_the_module() {
    let nine = ["a", "b", "c", "d", "e", "f", "g", "h", "i"].map(|name| field(name, Kind::Text)).to_vec();
    let many = (0..=MAX_DRAFT_FIELDS)
        .fold(bad(), |screen, index| screen.field(field(Box::leak(format!("f{index}").into_boxed_str()), Kind::Text)));
    let cases = [
        Screen::new("other.screen", "Title"),
        Screen::new("example", "Title"),
        Screen::new("example.Bad", "Title"),
        Screen::new("example.bad", " "),
        Screen::new("example.bad", "Two\nlines"),
        screen(),
        bad().target("Key", 10),
        bad().target("id", 10).target("id", 10),
        bad().target("id", 0),
        bad().target("id", 4096),
        bad().view("a").view("a"),
        many,
        with(field("Name", Kind::Text)),
        with(field("name", Kind::Text)).field(field("name", Kind::Bool)),
        with(field("name", Kind::Text)).user_only("name"),
        with(field("api_key", Kind::Text)),
        with(Field::new("name", "", Kind::Text)),
        with(field("mode", Kind::Enum(&[]))),
        with(field("count", Kind::Int { min: 2, max: 1 })),
        with(field("name", Kind::Text).max_bytes(9 << 10)),
        list(Vec::new()),
        list(nine),
        list(vec![field("a", Kind::Text), field("a", Kind::Text)]),
        list(vec![field("password", Kind::Text)]),
        list(vec![field("a", Kind::Multiline { syntax: "" })]),
        list(vec![field("a", Kind::List(vec![field("b", Kind::Text)]))]),
    ];
    for (index, case) in cases.into_iter().enumerate() {
        let registry = Registry::default();
        assert!(registry.register(Arc::new(Made("example", vec![screen(), case]))).is_err(), "case {index}");
        assert!(registry.modules().is_empty(), "case {index}");
        assert!(registry.screen("example.good").is_none(), "case {index}");
    }
    assert!(Registry::default().register(Arc::new(Made("Example", Vec::new()))).is_err());
}

#[test]
fn a_module_id_is_taken_once() {
    let registry = Registry::default();
    registry.register(Arc::new(Made("example", vec![screen()]))).unwrap();
    assert!(registry.register(Arc::new(Made("example", vec![Screen::new("example.more", "More")]))).is_err());
    assert!(registry.screen("example.more").is_none());
    assert_eq!(registry.modules()[0].screens.len(), 1);
}

#[test]
fn a_field_gets_the_room_of_its_kind_and_a_stored_name_may_look_secret() {
    let screen = screen()
        .field(field("name", Kind::Text))
        .field(field("body", Kind::Multiline { syntax: "" }))
        .field(field("api_key", Kind::SecretRef))
        .field(field("items", Kind::List(vec![field("token", Kind::SecretRef)])));
    let registry = Registry::default();
    registry.register(Arc::new(Made("example", vec![screen]))).unwrap();
    let registered = &registry.modules()[0].screens[0];
    assert_eq!(registered.fields[0].max_bytes, DEFAULT_FIELD_BYTES);
    assert_eq!(registered.fields[1].max_bytes, MAX_MULTILINE_BYTES);
    assert_eq!(registered.fields[3].max_bytes, MAX_DRAFT_BYTES);
    let Kind::List(attributes) = &registered.fields[3].kind else { panic!("the list is gone") };
    assert_eq!(attributes[0].max_bytes, DEFAULT_FIELD_BYTES);
}

struct Acting(Vec<Action>);

impl UiModule for Acting {
    fn id(&self) -> &'static str {
        "example"
    }

    fn screens(&self) -> Vec<Screen> {
        vec![screen()]
    }

    fn actions(&self) -> Vec<Action> {
        self.0.clone()
    }
}

#[test]
fn a_bad_action_registers_nothing_of_the_module() {
    let good = || Action::new("example.send", "Send", screen().id);
    let bad = [
        vec![Action::new("other.send", "Send", screen().id)],
        vec![Action::new("example", "Send", screen().id)],
        vec![Action::new("example.send", "two\nlines", screen().id)],
        vec![Action::new("example.send", "Send", "example.none")],
        vec![good().count("Sent")],
        vec![good().count("sent").count("sent")],
        vec![good().field("a", FieldLife::Fixed).field("a", FieldLife::Changes)],
        vec![good(), good()],
        // Counts are never cut, so the outcome must have room for all of them.
        vec![good().count("a_name_that_is_longer_than_it_may_be")],
        vec![["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m"].into_iter().fold(good(), Action::count)],
    ];
    for actions in bad {
        let registry = Registry::default();
        assert!(registry.register(Arc::new(Acting(actions))).is_err());
        assert!(registry.modules().is_empty());
    }
    let registry = Registry::default();
    registry.register(Arc::new(Acting(vec![good()]))).unwrap();
    assert_eq!(registry.modules()[0].actions.len(), 1);
}

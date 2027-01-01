//! The module table and the rail's press rule (FUG-448).

use super::*;

#[test]
fn a_section_is_only_reached_by_its_own_item() {
    for kind in [SlotKind::Inbox, SlotKind::Accounts, SlotKind::Vault, SlotKind::Tasks, SlotKind::Ssh] {
        let got = press(kind, Section::Database, true, SlotKind::Session);
        assert_eq!(got, Press { section: Section::Database, sidebar_open: true, open_slot: true }, "{kind:?}");
    }
    let got = press(SlotKind::Api, Section::Sessions, false, SlotKind::Session);
    assert_eq!(got, Press { section: Section::Api, sidebar_open: false, open_slot: true });
}

#[test]
fn code_is_a_slot_that_leaves_the_sidebar_as_it_is() {
    for open in [true, false] {
        let got = press(SlotKind::Code, Section::Sessions, open, SlotKind::Session);
        assert_eq!(got, Press { section: Section::Sessions, sidebar_open: open, open_slot: true });
    }
    assert!(Section::of(SlotKind::Code).is_none() && has_view(SlotKind::Code));
}

#[test]
fn sessions_brings_its_slot_forward_and_hides_only_when_there_is_nothing_else_to_do() {
    let forward = Press { section: Section::Sessions, sidebar_open: true, open_slot: true };
    assert_eq!(press(SlotKind::Session, Section::Sessions, true, SlotKind::Inbox), forward);
    assert_eq!(press(SlotKind::Session, Section::Database, true, SlotKind::Session), forward);
    assert_eq!(press(SlotKind::Session, Section::Sessions, false, SlotKind::Session), forward);
    let hidden = Press { section: Section::Sessions, sidebar_open: false, open_slot: false };
    assert_eq!(press(SlotKind::Session, Section::Sessions, true, SlotKind::Session), hidden);
}

#[test]
fn the_modules_with_a_view_are_the_ones_built() {
    let built = [SlotKind::Session, SlotKind::Inbox, SlotKind::Accounts, SlotKind::Vault, SlotKind::Code, SlotKind::Database];
    assert!(built.into_iter().all(has_view));
    assert!(![SlotKind::Api, SlotKind::Memory].into_iter().any(has_view));
}

#[test]
fn database_shows_its_sidebar_and_hides_it_when_pressed_again_in_its_slot() {
    use SlotKind::{Database, Inbox};
    let shown = Press { section: Section::Database, sidebar_open: true, open_slot: true };
    let hidden = Press { section: Section::Database, sidebar_open: false, open_slot: false };
    assert_eq!(press(Database, Section::Sessions, true, Database), shown, "another section shows");
    assert_eq!(press(Database, Section::Database, true, Inbox), shown, "its slot comes forward first");
    assert_eq!(press(Database, Section::Database, true, Database), hidden);
    assert_eq!(press(Database, Section::Database, false, Database), shown, "a hidden sidebar comes back");
    // The palette's command hides nothing.
    assert_eq!(command(Database, Section::Database, true, Database), shown);
    assert_eq!(command(Database, Section::Sessions, false, Inbox), shown);
}

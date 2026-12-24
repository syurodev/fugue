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
fn files_selects_then_hides_and_opens_no_slot() {
    let shown = press(SlotKind::File, Section::Sessions, true, SlotKind::Session);
    assert_eq!(shown, Press { section: Section::Files, sidebar_open: true, open_slot: false });
    let hidden = press(SlotKind::File, Section::Files, true, SlotKind::Session);
    assert_eq!(hidden, Press { section: Section::Files, sidebar_open: false, open_slot: false });
    assert!(press(SlotKind::File, Section::Files, false, SlotKind::Session).sidebar_open);
}

#[test]
fn sessions_brings_its_slot_forward_and_hides_only_when_there_is_nothing_else_to_do() {
    let forward = Press { section: Section::Sessions, sidebar_open: true, open_slot: true };
    assert_eq!(press(SlotKind::Session, Section::Sessions, true, SlotKind::Inbox), forward);
    assert_eq!(press(SlotKind::Session, Section::Files, true, SlotKind::Session), forward);
    assert_eq!(press(SlotKind::Session, Section::Sessions, false, SlotKind::Session), forward);
    let hidden = Press { section: Section::Sessions, sidebar_open: false, open_slot: false };
    assert_eq!(press(SlotKind::Session, Section::Sessions, true, SlotKind::Session), hidden);
}

#[test]
fn the_modules_with_a_view_are_the_ones_built() {
    let built = [SlotKind::Session, SlotKind::Inbox, SlotKind::Accounts, SlotKind::Vault];
    assert!(built.into_iter().all(has_view));
    assert!(![SlotKind::File, SlotKind::Memory].into_iter().any(has_view));
}

#[test]
fn the_files_item_waits_for_its_section_and_not_for_the_file_slot() {
    assert_eq!(in_rail(SlotKind::File), Section::Files.has_view());
    assert!(in_rail(SlotKind::Session) && in_rail(SlotKind::Vault) && !in_rail(SlotKind::Database));
}

//! The payload rules of the grid: one slot per owner, pruned with its slot, carried by moves, and never printed.

use super::*;
use crate::grid_types::{Preset, Split};

fn memory(workspace: &str) -> SlotPayload {
    SlotPayload::Memory { workspace_id: workspace.to_owned() }
}

fn check(grid: &GridModel) {
    assert_eq!(grid.is_consistent(), Ok(()));
}

fn two_slots() -> (GridModel, SlotId, SlotId) {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = grid.split(first, Split::Right).unwrap();
    (grid, first, second)
}

#[test]
fn several_memory_slots_open_one_per_owner() {
    let (mut grid, first, second) = two_slots();
    let third = grid.split(second, Split::Down).unwrap();
    assert_eq!(grid.open_payload(first, memory("w1")), Opened::Opened(first));
    assert_eq!(grid.open_payload(second, memory("w2")), Opened::Opened(second));
    // The same owner is focused where it is.
    assert_eq!(grid.open_payload(third, memory("w1")), Opened::Focused(first));
    assert_eq!(grid.payload_in(third), None);
    check(&grid);
}

#[test]
fn a_payload_kind_cannot_be_opened_without_one_and_an_unusable_one_is_refused() {
    let (mut grid, first, _) = two_slots();
    assert_eq!(grid.open_kind(first, SlotKind::Memory), Opened::Refused);
    assert_eq!(grid.open_beside_active(SlotKind::Memory), Opened::Refused);
    for bad in [memory(""), memory("a b")] {
        assert_eq!(grid.open_payload(first, bad.clone()), Opened::Refused, "{bad:?}");
    }
    check(&grid);
}

#[test]
fn closing_the_code_slot_keeps_its_files() {
    let (mut grid, first, second) = two_slots();
    assert_eq!(grid.open_kind(second, SlotKind::Code), Opened::Opened(second));
    assert_eq!(grid.open_kind(first, SlotKind::Code), Opened::Focused(second), "one in a window");
    grid.code_mut().open("w1", crate::CodeTab { path: "a".into(), ..Default::default() });
    assert!(grid.close(second));
    assert_eq!(grid.code().tabs().len(), 1);
    check(&grid);
}

#[test]
fn the_new_modules_open_once() {
    for kind in [SlotKind::Tasks, SlotKind::Workitems, SlotKind::Ssh, SlotKind::Api, SlotKind::Database, SlotKind::ArgoCd] {
        let (mut grid, first, second) = two_slots();
        assert_eq!(grid.open_kind(first, kind), Opened::Opened(first));
        assert_eq!(grid.open_kind(second, kind), Opened::Focused(first), "{kind:?}");
        check(&grid);
    }
}

#[test]
fn a_payload_follows_moves_swaps_drops_and_presets() {
    let (mut grid, first, second) = two_slots();
    grid.open_payload(first, memory("w0"));
    grid.open_payload(second, memory("w1"));
    assert!(grid.move_slot(first, Direction::Right));
    assert!(grid.make_main(first));
    assert!(grid.drop_slot(first, second, crate::grid_types::DropZone::Bottom));
    grid.apply_preset(Preset::TwoByTwo);
    assert_eq!(grid.payload_in(first), Some(&memory("w0")));
    assert_eq!(grid.payload_in(second), Some(&memory("w1")));
    check(&grid);
}

#[test]
fn a_payload_goes_with_its_slot_or_its_kind() {
    let (mut grid, first, second) = two_slots();
    grid.open_payload(first, memory("w0"));
    grid.open_payload(second, memory("w1"));
    assert!(grid.close(second));
    assert_eq!(grid.payload_in(second), None);
    grid.open_kind(first, SlotKind::Inbox);
    assert_eq!(grid.payload_in(first), None);
    check(&grid);
    // The last slot is emptied, not removed.
    grid.open_payload(first, memory("w0"));
    assert!(grid.close(first));
    assert_eq!(grid.payload_in(first), None);
    check(&grid);
    // A preset with fewer cells cuts the slot and its payload.
    let (mut grid, first, second) = two_slots();
    grid.open_payload(first, memory("w1"));
    grid.open_payload(second, memory("w2"));
    grid.apply_preset(Preset::OneUp);
    assert_eq!(grid.payload_in(first), None);
    assert_eq!(grid.payload_in(second), Some(&memory("w2")));
    check(&grid);
}

#[test]
fn a_session_slot_that_takes_a_payload_shows_no_session() {
    let mut grid = GridModel::new();
    let slot = grid.active();
    assert!(grid.set_session(slot, "s1"));
    grid.open_payload(slot, memory("w0"));
    assert!(grid.shown_sessions().is_empty());
    check(&grid);
}

#[test]
fn debug_text_holds_no_id_and_no_path() {
    let (mut grid, first, second) = two_slots();
    grid.set_session(first, "secret-session");
    grid.open_payload(second, memory("secret-ws"));
    grid.code_mut().open("secret-ws", crate::CodeTab { path: "/secret/path".into(), ..Default::default() });
    for text in [format!("{grid:?}"), format!("{:?}", memory("secret-ws")), format!("{:?}", grid.snapshot())] {
        assert!(!text.contains("secret"), "{text}");
    }
}

//! `open_beside_active`: where a module opens when the user is reading something else.

use super::super::tests::{check, custom, kinds, split};
use super::super::*;

#[test]
fn grid_model_open_beside_active_keeps_the_active_slot_on_screen() {
    // Focus an existing slot first.
    let mut grid = custom();
    let inbox = grid.slots()[1].id;
    assert_eq!(grid.open_beside_active(SlotKind::Inbox), Opened::Focused(inbox));
    check(&grid);

    // Then an Empty slot.
    let mut grid = custom();
    let empty = grid.slots()[2].id;
    assert_eq!(grid.open_beside_active(SlotKind::Vault), Opened::Opened(empty));
    check(&grid);
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Inbox, SlotKind::Vault, SlotKind::Accounts]);

    // Then a split to the right of the active slot.
    let mut grid = GridModel::new();
    let session = grid.active();
    let opened = grid.open_beside_active(SlotKind::Inbox);
    check(&grid);
    assert!(matches!(opened, Opened::Opened(made) if made != session));
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Inbox]);
    assert_eq!(grid.slot(session).map(|s| s.kind), Some(SlotKind::Session));

    // Only a full grid replaces the active slot.
    let mut grid = full_of_modules();
    let first = grid.slots()[0].id;
    assert!(grid.focus(first));
    assert_eq!(grid.open_beside_active(SlotKind::Inbox), Opened::Opened(first));
    check(&grid);
    assert_eq!(kinds(&grid), vec![SlotKind::Inbox, SlotKind::Accounts, SlotKind::Vault]);
}

#[test]
fn grid_model_open_beside_active_for_an_open_kind_makes_no_room() {
    // Session | Inbox, no Empty slot, the Session active: the Inbox is focused and nothing is split.
    let mut grid = GridModel::new();
    let session = grid.active();
    let right = split(&mut grid, session, Split::Right);
    assert_eq!(grid.open_kind(right, SlotKind::Inbox), Opened::Opened(right));
    assert!(grid.focus(session));
    assert_eq!(grid.open_beside_active(SlotKind::Inbox), Opened::Focused(right));
    check(&grid);
    assert_eq!(grid.slots().len(), 2);
    assert_eq!(grid.active(), right);

    // Same with a full grid and a maximized slot.
    let mut grid = full_of_modules();
    let [first, _, last] = [0, 1, 2].map(|i| grid.slots()[i].id);
    assert!(grid.toggle_maximize(first));
    assert_eq!(grid.open_beside_active(SlotKind::Vault), Opened::Focused(last));
    check(&grid);
    assert_eq!(grid.slots().len(), 3);
    assert_eq!(grid.maximized(), Some(last));
}

/// Session | Accounts | Vault: three columns, no Empty slot, the Vault active.
fn full_of_modules() -> GridModel {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = split(&mut grid, first, Split::Right);
    let third = split(&mut grid, second, Split::Right);
    assert_eq!(grid.open_kind(second, SlotKind::Accounts), Opened::Opened(second));
    assert_eq!(grid.open_kind(third, SlotKind::Vault), Opened::Opened(third));
    check(&grid);
    grid
}

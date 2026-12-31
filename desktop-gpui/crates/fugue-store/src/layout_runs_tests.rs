//! FUG-712: a Subagents slot is saved as if it were closed.

use super::*;
use crate::grid_types::Split;

fn saved(grid: &GridModel) -> (Vec<Vec<SlotKind>>, usize) {
    let bytes = encode(grid, None).unwrap_or_else(|| panic!("not encoded"));
    let Decoded::Restored(restored) = decode(&bytes) else { panic!("not restored") };
    let snapshot = restored.grid.snapshot();
    (snapshot.columns.iter().map(|column| column.rows.iter().map(|row| row.kind).collect()).collect(), snapshot.active)
}

#[test]
fn a_run_slot_leaves_no_hole() {
    let mut grid = GridModel::new();
    let first = grid.active();
    grid.open_kind(first, SlotKind::Inbox);
    let run = grid.split(first, Split::Right).unwrap_or_else(|| panic!("no split"));
    grid.open_kind(run, SlotKind::Subagents);
    let last = grid.split(run, Split::Right).unwrap_or_else(|| panic!("no split"));
    grid.open_kind(last, SlotKind::Vault);
    grid.focus(last);
    assert_eq!(saved(&grid), (vec![vec![SlotKind::Inbox], vec![SlotKind::Vault]], 1));
    grid.focus(run);
    assert_eq!(saved(&grid).1, 0, "the one before it");
    grid.close(first);
    grid.close(last);
    assert_eq!(saved(&grid), (vec![vec![SlotKind::Empty]], 0));
}

/// A run slot that fills the window leaves nothing filling it; another slot goes on to, at its new place.
#[test]
fn a_maximized_run_slot_is_not_restored_as_another() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let run = grid.split(first, Split::Right).unwrap_or_else(|| panic!("no split"));
    grid.open_kind(run, SlotKind::Subagents);
    let last = grid.split(run, Split::Right).unwrap_or_else(|| panic!("no split"));
    grid.open_kind(last, SlotKind::Vault);
    assert!(grid.toggle_maximize(run));
    assert_eq!(grid.snapshot().without_runs().maximized, None);
    assert!(grid.toggle_maximize(run));
    assert!(grid.toggle_maximize(last));
    assert_eq!(grid.snapshot().without_runs().maximized, Some(1));
}

//! FUG-712: where a new Subagents slot stands.

use super::GridModel;
use crate::grid_types::{SlotId, SlotKind};

fn kinds(grid: &GridModel) -> Vec<SlotKind> {
    grid.slots().iter().map(|slot| slot.kind).collect()
}

fn ids(grid: &GridModel) -> Vec<SlotId> {
    grid.slots().iter().map(|slot| slot.id).collect()
}

#[test]
fn new_slots_fill_the_grid_of_six_and_replace_nothing_kept() {
    let mut grid = GridModel::new();
    let session = grid.active();
    let mut made = Vec::new();
    for count in 2..=6 {
        // The press is in the session's slot each time.
        grid.focus(session);
        let slot = grid.open_run_slot(|_| true).unwrap_or_else(|| panic!("no slot number {count}"));
        assert_eq!((grid.active(), grid.slots().len()), (slot, count));
        made.push(slot);
    }
    grid.focus(session);
    let before = kinds(&grid);
    assert_eq!(grid.open_run_slot(|_| true), None);
    assert_eq!(kinds(&grid), before);
    assert!(grid.slot(session).is_some_and(|slot| slot.kind == SlotKind::Session));
}

#[test]
fn a_full_grid_gives_up_the_slot_used_longest_ago_that_is_not_kept() {
    let mut grid = GridModel::new();
    let session = grid.active();
    while grid.slots().len() < 6 {
        grid.focus(session);
        grid.open_run_slot(|_| false);
    }
    let all = ids(&grid);
    for slot in &all {
        grid.focus(*slot);
    }
    grid.focus(session);
    let oldest = all.iter().copied().find(|slot| *slot != session);
    let kept = [session];
    assert_eq!(grid.open_run_slot(|slot| kept.contains(&slot)), oldest);
}

#[test]
fn an_empty_slot_is_taken_before_the_grid_is_split() {
    let mut grid = GridModel::new();
    let session = grid.active();
    let empty = grid.split(session, crate::grid_types::Split::Right).unwrap_or(session);
    grid.focus(session);
    assert_eq!(grid.open_run_slot(|_| true), Some(empty));
    assert_eq!(grid.slots().len(), 2);
}

#[test]
fn the_last_active_of_some_slots() {
    let mut grid = GridModel::new();
    let session = grid.active();
    let first = grid.open_run_slot(|_| true).unwrap_or(session);
    let second = grid.open_run_slot(|_| true).unwrap_or(session);
    assert_eq!(grid.last_active(&[first, second]), Some(second));
    grid.focus(first);
    grid.focus(session);
    assert_eq!(grid.last_active(&[first, second]), Some(first));
    assert_eq!(grid.last_active(&[]), None);
}

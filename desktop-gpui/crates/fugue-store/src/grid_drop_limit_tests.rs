//! `drop_slot` at the limits: 3 columns and 2 rows, with the limit counted after the source's column is gone (FUG-434).

use super::super::tests::{check, custom, kinds};
use super::super::*;
use super::drop_tests::{drop_ok, drop_refused, shape};
use crate::grid_types::DropZone;

#[test]
fn grid_drop_beside_is_refused_at_three_columns_when_the_source_keeps_its_column() {
    // Session | Inbox over Empty | Accounts: the Empty slot shares a column, so a fourth column would be needed.
    let mut grid = custom();
    let (session, empty, accounts) = (grid.slots()[0].id, grid.slots()[2].id, grid.slots()[3].id);
    drop_refused(&mut grid, empty, session, DropZone::Left);
    drop_refused(&mut grid, empty, accounts, DropZone::Right);
    drop_refused(&mut grid, empty, session, DropZone::Right);
    assert_eq!(grid.columns().len(), 3);
}

#[test]
fn grid_drop_beside_is_allowed_at_three_columns_when_it_frees_the_sources_column() {
    let mut grid = custom();
    let (session, accounts) = (grid.slots()[0].id, grid.slots()[3].id);
    let (inbox, empty) = (grid.slots()[1].id, grid.slots()[2].id);
    // The Accounts column is emptied, so the limit is counted at 2 columns: it goes left of the Session.
    drop_ok(&mut grid, accounts, session, DropZone::Left);
    assert_eq!(shape(&grid)[..2], [vec![accounts], vec![session]]);
    assert_eq!(grid.columns().len(), 3);
    assert_eq!(kinds(&grid), vec![SlotKind::Accounts, SlotKind::Session, SlotKind::Inbox, SlotKind::Empty]);
    // And the Session goes to the right of the middle column.
    drop_ok(&mut grid, session, inbox, DropZone::Right);
    assert_eq!(shape(&grid), vec![vec![accounts], vec![inbox, empty], vec![session]]);
}

#[test]
fn grid_drop_above_or_below_is_refused_when_the_targets_column_has_two_rows() {
    let mut grid = custom();
    let (inbox, empty, accounts) = (grid.slots()[1].id, grid.slots()[2].id, grid.slots()[3].id);
    for zone in [DropZone::Top, DropZone::Bottom] {
        drop_refused(&mut grid, accounts, inbox, zone);
        drop_refused(&mut grid, accounts, empty, zone);
    }
    // A column of one row still takes it, and the emptied column goes.
    let session = grid.slots()[0].id;
    drop_ok(&mut grid, accounts, session, DropZone::Bottom);
    assert_eq!(shape(&grid), vec![vec![session, accounts], vec![inbox, empty]]);
}

#[test]
fn grid_drop_into_a_full_column_is_allowed_when_the_source_leaves_it() {
    // The column has two rows; one of them is moved above the other one's column mate in another column.
    let mut grid = custom();
    let (session, inbox, empty) = (grid.slots()[0].id, grid.slots()[1].id, grid.slots()[2].id);
    drop_ok(&mut grid, empty, session, DropZone::Top);
    assert_eq!(shape(&grid)[..2], [vec![empty, session], vec![inbox]]);
    // Moving within the same full column is a reorder, not a refusal.
    drop_ok(&mut grid, session, empty, DropZone::Top);
    assert_eq!(shape(&grid)[0], vec![session, empty]);
}

#[test]
fn grid_drop_two_by_two_refuses_a_third_row_and_swaps_across_columns() {
    let mut grid = GridModel::new();
    grid.apply_preset(Preset::TwoByTwo);
    check(&grid);
    let slots: Vec<SlotId> = grid.slots().iter().map(|s| s.id).collect();
    // Column 0 holds slots[0..2], column 1 holds slots[2..4]: nothing can go above or below across them.
    drop_refused(&mut grid, slots[0], slots[2], DropZone::Top);
    drop_refused(&mut grid, slots[3], slots[0], DropZone::Bottom);
    // A third column is fine: the source keeps its column, 2 + 1 = 3.
    drop_ok(&mut grid, slots[0], slots[3], DropZone::Right);
    assert_eq!(grid.columns().len(), 3);
    // Now at 3 columns with the first column down to one slot: moving it frees that column, so a side drop works.
    drop_ok(&mut grid, slots[1], slots[3], DropZone::Right);
    assert_eq!(grid.columns().len(), 3);
}

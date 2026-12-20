//! `drop_slot` and `DropZone`: each zone, swap, the no-op cases and the weights (FUG-434).

use super::super::tests::{check, custom, kinds, split};
use super::super::*;
use crate::grid_types::{DropZone, MIN_SHARE};

/// The slots of each column, top to bottom, as ids.
pub(super) fn shape(grid: &GridModel) -> Vec<Vec<SlotId>> {
    grid.columns().iter().map(|c| c.rows.iter().map(|cell| cell.slot.id).collect()).collect()
}

fn weights(grid: &GridModel) -> (Vec<f32>, Vec<Vec<f32>>) {
    (grid.columns().iter().map(|c| c.weight).collect(), grid.columns().iter().map(|c| c.rows.iter().map(|r| r.weight).collect()).collect())
}

/// Session | Inbox, two columns of one slot.
fn two_up() -> (GridModel, SlotId, SlotId) {
    let mut grid = GridModel::new();
    let session = grid.active();
    let right = split(&mut grid, session, Split::Right);
    assert_eq!(grid.open_kind(right, SlotKind::Inbox), Opened::Opened(right));
    check(&grid);
    (grid, session, right)
}

/// Does the drop and checks the invariants after it, drop or not.
pub(super) fn drop_ok(grid: &mut GridModel, source: SlotId, target: SlotId, zone: DropZone) {
    assert!(grid.can_drop(source, target, zone), "{zone:?} was refused");
    assert!(grid.drop_slot(source, target, zone), "{zone:?} was refused");
    check(grid);
    assert_eq!(grid.active(), source, "the dragged slot is not active");
}

/// The drop is refused: `can_drop` says so and the grid is exactly as it was.
pub(super) fn drop_refused(grid: &mut GridModel, source: SlotId, target: SlotId, zone: DropZone) {
    let before = grid.clone();
    assert!(!grid.can_drop(source, target, zone), "{zone:?} was allowed");
    assert!(!grid.drop_slot(source, target, zone), "{zone:?} was allowed");
    check(grid);
    assert_eq!(*grid, before, "a refused drop changed the grid");
}

#[test]
fn grid_drop_zone_centre_is_swap_and_the_nearest_edge_decides_elsewhere() {
    assert_eq!(DropZone::at(0.5, 0.5), Some(DropZone::Center));
    assert_eq!(DropZone::at(0.31, 0.69), Some(DropZone::Center));
    assert_eq!(DropZone::at(0.29, 0.5), Some(DropZone::Left));
    assert_eq!(DropZone::at(0.71, 0.5), Some(DropZone::Right));
    assert_eq!(DropZone::at(0.5, 0.29), Some(DropZone::Top));
    assert_eq!(DropZone::at(0.5, 0.71), Some(DropZone::Bottom));
    // Corners go to the nearer edge in each axis' own share.
    assert_eq!(DropZone::at(0.05, 0.2), Some(DropZone::Left));
    assert_eq!(DropZone::at(0.2, 0.05), Some(DropZone::Top));
    assert_eq!(DropZone::at(0.95, 0.9), Some(DropZone::Right));
    assert_eq!(DropZone::at(0.9, 0.95), Some(DropZone::Bottom));
    assert_eq!(DropZone::at(0.0, 0.0), Some(DropZone::Left));
    assert_eq!(DropZone::at(-0.01, 0.5), None);
    assert_eq!(DropZone::at(0.5, 1.01), None);
    assert_eq!(DropZone::at(f32::NAN, 0.5), None);
}

#[test]
fn grid_drop_centre_swaps_the_two_slots_and_keeps_every_weight() {
    let mut grid = custom();
    assert!(grid.resize_columns(0, 0.9));
    assert!(grid.resize_rows(1, 0, 0.8));
    check(&grid);
    let before = weights(&grid);
    let (session, accounts) = (grid.slots()[0].id, grid.slots()[3].id);
    drop_ok(&mut grid, accounts, session, DropZone::Center);
    assert_eq!(kinds(&grid), vec![SlotKind::Accounts, SlotKind::Inbox, SlotKind::Empty, SlotKind::Session]);
    assert_eq!(weights(&grid), before);
}

#[test]
fn grid_drop_swap_works_inside_one_column_and_when_maximized_is_refused() {
    let mut grid = custom();
    let (inbox, empty) = (grid.slots()[1].id, grid.slots()[2].id);
    drop_ok(&mut grid, empty, inbox, DropZone::Center);
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Empty, SlotKind::Inbox, SlotKind::Accounts]);

    assert!(grid.toggle_maximize(inbox));
    drop_refused(&mut grid, inbox, empty, DropZone::Center);
    drop_refused(&mut grid, inbox, empty, DropZone::Left);
    assert_eq!(grid.maximized(), Some(inbox));
}

#[test]
fn grid_drop_on_itself_or_an_unknown_slot_is_a_no_op() {
    let mut grid = custom();
    let slots: Vec<SlotId> = grid.slots().iter().map(|s| s.id).collect();
    for id in &slots {
        for zone in [DropZone::Left, DropZone::Right, DropZone::Top, DropZone::Bottom, DropZone::Center] {
            drop_refused(&mut grid, *id, *id, zone);
        }
    }
    let (mut lone, session, _) = two_up();
    let gone = SlotId(99);
    drop_refused(&mut lone, gone, session, DropZone::Center);
    drop_refused(&mut lone, session, gone, DropZone::Center);
}

#[test]
fn grid_drop_left_and_right_make_a_column_beside_the_target_with_an_equal_share() {
    // Session | Inbox over Empty: the Empty slot goes left of the Session: a third column holding it.
    let mut grid = GridModel::new();
    let session = grid.active();
    let right = split(&mut grid, session, Split::Right);
    let below = split(&mut grid, right, Split::Down);
    drop_ok(&mut grid, below, session, DropZone::Left);
    assert_eq!(shape(&grid), vec![vec![below], vec![session], vec![right]]);
    let (columns, rows) = weights(&grid);
    assert!(columns.iter().all(|w| (w - 1.0).abs() < 1e-4), "{columns:?}");
    assert!(rows.iter().flatten().all(|w| (w - 1.0).abs() < 1e-4), "{rows:?}");

    let (mut grid, session, inbox) = two_up();
    let below = split(&mut grid, inbox, Split::Down);
    drop_ok(&mut grid, below, session, DropZone::Right);
    assert_eq!(shape(&grid), vec![vec![session], vec![below], vec![inbox]]);
}

#[test]
fn grid_drop_top_and_bottom_go_into_the_targets_column() {
    // Session | Inbox | Accounts: the Accounts slot goes above the Inbox, its own column is gone.
    let (mut grid, session, inbox) = two_up();
    let third = split(&mut grid, inbox, Split::Right);
    drop_ok(&mut grid, third, inbox, DropZone::Top);
    assert_eq!(shape(&grid), vec![vec![session], vec![third, inbox]]);
    let (_, rows) = weights(&grid);
    assert!(rows[1].iter().all(|w| (w - 1.0).abs() < 1e-4), "{rows:?}");

    let (mut grid, session, inbox) = two_up();
    drop_ok(&mut grid, session, inbox, DropZone::Bottom);
    assert_eq!(shape(&grid), vec![vec![inbox, session]]);
    assert_eq!(grid.columns().len(), 1);
}

#[test]
fn grid_drop_inside_one_column_reorders_it_and_a_drop_that_lands_in_place_is_refused() {
    let (mut grid, _, inbox) = two_up();
    let below = split(&mut grid, inbox, Split::Down);
    // Already above: Top of the one below it, and Bottom of the one above it, are where they are.
    drop_refused(&mut grid, inbox, below, DropZone::Top);
    drop_refused(&mut grid, below, inbox, DropZone::Bottom);
    drop_ok(&mut grid, inbox, below, DropZone::Bottom);
    assert_eq!(shape(&grid)[1], vec![below, inbox]);

    // A lone slot beside the column it already stands next to.
    let (mut grid, session, inbox) = two_up();
    drop_refused(&mut grid, session, inbox, DropZone::Left);
    drop_refused(&mut grid, inbox, session, DropZone::Right);
    drop_ok(&mut grid, session, inbox, DropZone::Right);
    assert_eq!(shape(&grid), vec![vec![inbox], vec![session]]);
}

#[test]
fn grid_drop_keeps_every_weight_above_the_floor_even_from_a_skewed_grid() {
    let (mut grid, session, inbox) = two_up();
    let below = split(&mut grid, inbox, Split::Down);
    assert!(grid.resize_columns(0, 0.01));
    assert!(grid.resize_rows(1, 0, 0.01));
    check(&grid);
    // Into a third column beside a 15% one, then back on top of a 15% row.
    drop_ok(&mut grid, below, session, DropZone::Left);
    let total: f32 = grid.columns().iter().map(|c| c.weight).sum();
    assert!(grid.columns().iter().all(|c| c.weight >= MIN_SHARE * total - 1e-4));
    drop_ok(&mut grid, below, inbox, DropZone::Top);
    check(&grid);
}

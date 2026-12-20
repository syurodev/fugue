use std::collections::HashSet;

use super::*;
use crate::grid_types::MIN_SHARE;

fn kinds(grid: &GridModel) -> Vec<SlotKind> {
    grid.slots().iter().map(|s| s.kind).collect()
}

/// Every rule the model keeps whatever was done to it. Called after each operation of each test.
fn check(grid: &GridModel) {
    let columns = grid.columns();
    assert!((1..=MAX_COLUMNS).contains(&columns.len()), "columns: {}", columns.len());
    let finite = |w: f32| w.is_finite() && w > 0.0;
    for column in columns {
        assert!((1..=MAX_ROWS).contains(&column.rows.len()), "rows: {}", column.rows.len());
        assert!(finite(column.weight), "column weight {}", column.weight);
        assert!(column.rows.iter().all(|c| finite(c.weight)), "row weights");
    }
    let slots = grid.slots();
    let ids: HashSet<SlotId> = slots.iter().map(|s| s.id).collect();
    assert_eq!(ids.len(), slots.len(), "duplicate slot id");
    assert!(ids.contains(&grid.active()), "the active slot does not exist");
    if let Some(max) = grid.maximized() {
        assert!(ids.contains(&max), "the maximized slot does not exist");
        assert_eq!(max, grid.active(), "the maximized slot is not the active one");
    }
    let shown: Vec<SlotKind> = slots.iter().map(|s| s.kind).filter(|k| *k != SlotKind::Empty).collect();
    assert_eq!(shown.iter().collect::<HashSet<_>>().len(), shown.len(), "a kind is open twice");
    let total: f32 = columns.iter().map(|c| c.weight).sum();
    assert!(columns.iter().all(|c| c.weight >= MIN_SHARE * total - 1e-4), "a column is under the minimum share");
}

fn split(grid: &mut GridModel, id: SlotId, how: Split) -> SlotId {
    let made = grid.split(id, how);
    check(grid);
    let Some(made) = made else { panic!("split was refused") };
    made
}

/// Session | Inbox over Empty | Accounts: three columns, the middle one with two rows. The Session is active.
fn custom() -> GridModel {
    let mut grid = GridModel::new();
    let session = grid.active();
    let right = split(&mut grid, session, Split::Right);
    assert_eq!(grid.open_kind(right, SlotKind::Inbox), Opened::Opened(right));
    let below = split(&mut grid, right, Split::Down);
    let last = split(&mut grid, below, Split::Right);
    assert_eq!(grid.open_kind(last, SlotKind::Accounts), Opened::Opened(last));
    assert!(grid.focus(session));
    check(&grid);
    grid
}

#[test]
fn grid_model_starts_as_one_session_slot() {
    let grid = GridModel::new();
    check(&grid);
    assert_eq!(kinds(&grid), vec![SlotKind::Session]);
    assert_eq!(grid.preset(), Some(Preset::OneUp));
    assert_eq!(grid.active_kind(), SlotKind::Session);
    assert_eq!(grid.maximized(), None);
}

#[test]
fn grid_model_refuses_a_fourth_column() {
    let mut grid = GridModel::new();
    let first = grid.active();
    split(&mut grid, first, Split::Right);
    split(&mut grid, first, Split::Right);
    assert_eq!(grid.columns().len(), 3);
    assert!(!grid.can_split(first, Split::Right));
    assert_eq!(grid.split(first, Split::Right), None);
    check(&grid);
    assert_eq!(grid.columns().len(), 3);
}

#[test]
fn grid_model_refuses_a_third_row() {
    let mut grid = GridModel::new();
    let first = grid.active();
    split(&mut grid, first, Split::Down);
    assert!(!grid.can_split(first, Split::Down));
    assert_eq!(grid.split(first, Split::Down), None);
    check(&grid);
    assert_eq!(grid.columns()[0].rows.len(), 2);
    // Another column still has room for its own rows.
    assert!(grid.can_split(first, Split::Right));
}

#[test]
fn grid_model_split_makes_an_active_empty_slot_and_restores_a_maximized_one() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = split(&mut grid, first, Split::Right);
    assert_eq!(grid.slot(second).map(|s| s.kind), Some(SlotKind::Empty));
    assert_eq!(grid.active(), second);
    assert!(grid.toggle_maximize(first));
    check(&grid);
    let third = split(&mut grid, first, Split::Down);
    assert_eq!(grid.maximized(), None);
    assert_eq!(grid.active(), third);
}

#[test]
fn grid_model_split_keeps_every_slot_above_the_minimum_share() {
    let mut grid = GridModel::new();
    let first = grid.active();
    split(&mut grid, first, Split::Right);
    // Drag the gutter so the first column is small, then split it: its two halves must stay usable.
    assert!(grid.resize_columns(0, 0.45));
    split(&mut grid, first, Split::Right);
    let total: f32 = grid.columns().iter().map(|c| c.weight).sum();
    assert!(grid.columns().iter().all(|c| c.weight >= MIN_SHARE * total - 1e-4));
    // The gutter next to the large column can still grow the small one beside it.
    assert!(grid.resize_columns(1, grid.columns()[1].weight + 0.1));
    check(&grid);
}

#[test]
fn grid_model_last_slot_is_not_closed_it_becomes_empty() {
    let mut grid = GridModel::new();
    let only = grid.active();
    assert!(grid.can_close(only));
    assert!(grid.close(only));
    check(&grid);
    assert_eq!(kinds(&grid), vec![SlotKind::Empty]);
    assert_eq!(grid.active(), only);
    assert!(!grid.can_close(only) && !grid.close(only));
    check(&grid);
    assert_eq!(kinds(&grid), vec![SlotKind::Empty]);
}

#[test]
fn grid_model_close_hands_the_active_slot_to_the_one_before() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = split(&mut grid, first, Split::Right);
    let third = split(&mut grid, second, Split::Right);
    assert!(grid.close(third));
    check(&grid);
    assert_eq!(grid.active(), second);
    assert!(grid.close(first));
    check(&grid);
    assert_eq!(grid.active(), second);
    assert_eq!(grid.columns().len(), 1);
}

#[test]
fn grid_model_closing_a_middle_slot_that_is_not_active_keeps_the_active_one_and_shares_its_room() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = split(&mut grid, first, Split::Right);
    let third = split(&mut grid, second, Split::Right);
    assert!(grid.focus(third));
    assert!(grid.close(second));
    check(&grid);
    assert_eq!(grid.active(), third);
    assert_eq!(grid.columns().len(), 2);
    let sum: f32 = grid.columns().iter().map(|c| c.weight).sum();
    assert!((sum - 2.0).abs() < 1e-4, "weights add up to the column count: {sum}");
}

#[test]
fn grid_model_closing_the_maximized_slot_restores_the_grid() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = split(&mut grid, first, Split::Right);
    assert!(grid.toggle_maximize(second));
    assert_eq!(grid.maximized(), Some(second));
    assert!(grid.close(second));
    check(&grid);
    assert_eq!(grid.maximized(), None);
    assert_eq!(grid.active(), first);
    assert_eq!(grid.slots().len(), 1);
}

#[test]
fn grid_model_maximize_follows_focus_and_a_lone_slot_has_nothing_to_maximize() {
    let mut grid = GridModel::new();
    let first = grid.active();
    assert!(!grid.can_maximize(first));
    let second = split(&mut grid, first, Split::Right);
    assert!(grid.toggle_maximize(first));
    assert!(grid.focus(second));
    check(&grid);
    assert_eq!(grid.maximized(), Some(second));
    assert!(grid.toggle_maximize(second));
    check(&grid);
    assert_eq!(grid.maximized(), None);
}

#[test]
fn grid_model_focus_with_an_unknown_id_changes_nothing() {
    let mut grid = custom();
    let before = grid.clone();
    let mut other = custom();
    let anchor = other.active();
    let stranger = split(&mut other, anchor, Split::Down);
    assert!(!grid.focus(stranger));
    assert_eq!(grid, before);
}

#[test]
fn grid_model_move_while_maximized_keeps_the_moved_slot_maximized() {
    let mut grid = custom();
    let inbox = grid.slots()[1].id;
    assert!(grid.toggle_maximize(inbox));
    assert!(grid.move_slot(inbox, Direction::Down));
    check(&grid);
    assert_eq!(grid.maximized(), Some(inbox));
    assert_eq!(grid.position(inbox), Some((1, 1)));
}

#[test]
fn grid_model_focus_nth_reads_columns_top_to_bottom() {
    let mut grid = custom();
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Inbox, SlotKind::Empty, SlotKind::Accounts]);
    assert!(grid.focus_nth(2));
    check(&grid);
    assert_eq!(grid.active_kind(), SlotKind::Empty);
    assert!(!grid.focus_nth(4));
    assert_eq!(grid.active_kind(), SlotKind::Empty);
}

#[test]
fn grid_model_a_kind_already_open_is_focused_not_duplicated() {
    let mut grid = custom();
    let empty = grid.slots()[2].id;
    let inbox = grid.slots()[1].id;
    assert_eq!(grid.open_kind(empty, SlotKind::Inbox), Opened::Focused(inbox));
    check(&grid);
    assert_eq!(grid.active(), inbox);
    assert_eq!(grid.slots().iter().filter(|s| s.kind == SlotKind::Inbox).count(), 1);
    assert_eq!(grid.open_kind(empty, SlotKind::Vault), Opened::Opened(empty));
    check(&grid);
    assert_eq!(grid.active_kind(), SlotKind::Vault);
    assert_eq!(grid.open_kind(empty, SlotKind::Empty), Opened::Refused);
}

#[test]
fn grid_model_opening_a_module_replaces_the_target_and_empty_may_repeat() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = split(&mut grid, first, Split::Right);
    split(&mut grid, second, Split::Right);
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Empty, SlotKind::Empty]);
    assert_eq!(grid.open_kind(first, SlotKind::Accounts), Opened::Opened(first));
    check(&grid);
    assert_eq!(kinds(&grid), vec![SlotKind::Accounts, SlotKind::Empty, SlotKind::Empty]);
}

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
    let Opened::Opened(made) = grid.open_beside_active(SlotKind::Inbox) else { panic!("not opened") };
    check(&grid);
    assert_ne!(made, session);
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Inbox]);
    assert_eq!(grid.slot(session).map(|s| s.kind), Some(SlotKind::Session));

    // Only a full grid replaces the active slot.
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = split(&mut grid, first, Split::Right);
    let third = split(&mut grid, second, Split::Right);
    for id in [second, third] {
        assert_eq!(grid.open_kind(id, if id == second { SlotKind::Accounts } else { SlotKind::Vault }), Opened::Opened(id));
    }
    assert!(grid.focus(first));
    assert_eq!(grid.open_beside_active(SlotKind::Inbox), Opened::Opened(first));
    check(&grid);
    assert_eq!(kinds(&grid), vec![SlotKind::Inbox, SlotKind::Accounts, SlotKind::Vault]);
}

#[test]
fn grid_model_preset_from_a_custom_layout_keeps_kinds_in_reading_order() {
    let mut grid = custom();
    assert_eq!(grid.preset(), None);
    grid.apply_preset(Preset::TwoByTwo);
    check(&grid);
    assert_eq!(grid.preset(), Some(Preset::TwoByTwo));
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Inbox, SlotKind::Accounts, SlotKind::Empty]);
    grid.apply_preset(Preset::TwoUp);
    check(&grid);
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Inbox]);
    grid.apply_preset(Preset::OneUp);
    check(&grid);
    assert_eq!(kinds(&grid), vec![SlotKind::Session]);
    grid.apply_preset(Preset::TwoByTwo);
    check(&grid);
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Empty, SlotKind::Empty, SlotKind::Empty]);
}

#[test]
fn grid_model_preset_keeps_the_active_slots_module_when_cells_run_out() {
    let mut grid = GridModel::new();
    grid.apply_preset(Preset::TwoByTwo);
    let ids: Vec<SlotId> = grid.slots().iter().map(|s| s.id).collect();
    for (id, kind) in ids.iter().zip([SlotKind::Session, SlotKind::Inbox, SlotKind::Accounts, SlotKind::Vault]).skip(1) {
        assert_eq!(grid.open_kind(*id, kind), Opened::Opened(*id));
    }
    assert!(grid.focus(ids[3]));
    check(&grid);
    grid.apply_preset(Preset::OneUp);
    check(&grid);
    assert_eq!(kinds(&grid), vec![SlotKind::Vault]);
    assert_eq!(grid.active_kind(), SlotKind::Vault);
    // With room for two, the active one still shows next to the first in reading order.
    grid.apply_preset(Preset::TwoByTwo);
    let ids: Vec<SlotId> = grid.slots().iter().map(|s| s.id).collect();
    assert_eq!(grid.open_kind(ids[1], SlotKind::Session), Opened::Opened(ids[1]));
    assert_eq!(grid.open_kind(ids[2], SlotKind::Inbox), Opened::Opened(ids[2]));
    assert!(grid.focus(ids[2]));
    grid.apply_preset(Preset::TwoUp);
    check(&grid);
    assert_eq!(grid.active_kind(), SlotKind::Inbox);
    assert_eq!(kinds(&grid), vec![SlotKind::Vault, SlotKind::Inbox]);
}

#[test]
fn grid_model_preset_restores_a_maximized_slot_and_resets_weights() {
    let mut grid = custom();
    let second = grid.slots()[1].id;
    assert!(grid.toggle_maximize(second));
    assert!(grid.resize_columns(0, 1.3));
    grid.apply_preset(Preset::TwoUp);
    check(&grid);
    assert_eq!(grid.maximized(), None);
    assert!(grid.columns().iter().all(|c| (c.weight - 1.0).abs() < 1e-6));
}

#[test]
fn grid_model_move_swaps_with_the_neighbour_and_make_main_goes_to_the_first_cell() {
    let mut grid = custom();
    let [session, inbox, empty, accounts] = [0, 1, 2, 3].map(|i| grid.slots()[i].id);
    assert!(!grid.can_move(session, Direction::Left) && !grid.can_move(session, Direction::Up));
    assert!(grid.can_move(inbox, Direction::Down));
    assert!(grid.move_slot(inbox, Direction::Down));
    check(&grid);
    assert_eq!(grid.position(inbox), Some((1, 1)));
    assert_eq!(grid.position(empty), Some((1, 0)));
    // The last column has one row: moving right from row 1 lands on its only cell.
    assert!(grid.move_slot(inbox, Direction::Right));
    check(&grid);
    assert_eq!(grid.position(inbox), Some((2, 0)));
    assert_eq!(grid.position(accounts), Some((1, 1)));
    assert!(grid.can_make_main(inbox));
    assert!(grid.make_main(inbox));
    check(&grid);
    assert_eq!(grid.position(inbox), Some((0, 0)));
    assert_eq!(grid.position(session), Some((2, 0)));
    assert!(!grid.can_make_main(inbox) && !grid.make_main(inbox));
    assert_eq!(grid.active(), inbox);
}

#[test]
fn grid_model_resize_clamps_so_no_slot_collapses() {
    let mut grid = GridModel::new();
    let first = grid.active();
    split(&mut grid, first, Split::Right);
    let total: f32 = grid.columns().iter().map(|c| c.weight).sum();
    assert!(grid.resize_columns(0, 100.0));
    assert!((grid.columns()[1].weight - MIN_SHARE * total).abs() < 1e-5);
    assert!(grid.resize_columns(0, -100.0));
    check(&grid);
    assert!((grid.columns()[0].weight - MIN_SHARE * total).abs() < 1e-5);
    assert!(!grid.resize_columns(0, f32::NAN) && !grid.resize_columns(1, 1.0));
}

#[test]
fn grid_model_resize_rows_clamps_and_leaves_other_columns_alone() {
    let mut grid = GridModel::new();
    let first = grid.active();
    split(&mut grid, first, Split::Down);
    split(&mut grid, first, Split::Right);
    assert!(grid.resize_rows(0, 0, 100.0));
    check(&grid);
    let rows = &grid.columns()[0].rows;
    assert!((rows[1].weight - MIN_SHARE * 2.0).abs() < 1e-5);
    assert!((rows[0].weight + rows[1].weight - 2.0).abs() < 1e-5);
    assert!(!grid.resize_rows(1, 0, 1.0) && !grid.resize_rows(9, 0, 1.0));
    assert_eq!(grid.columns()[1].rows[0].weight, 1.0);
}

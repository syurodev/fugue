use super::*;
use crate::grid_types::MIN_SHARE;

fn kinds(grid: &GridModel) -> Vec<SlotKind> {
    grid.slots().iter().map(|s| s.kind).collect()
}

fn active_id(grid: &GridModel) -> SlotId {
    grid.active()
}

/// Session | Inbox over Empty | Accounts: three columns, the middle one with two rows.
fn custom() -> GridModel {
    let mut grid = GridModel::new();
    let session = grid.active();
    let right = grid.split(session, Split::Right).unwrap_or(session);
    grid.open_kind(right, SlotKind::Inbox);
    let below = grid.split(right, Split::Down).unwrap_or(session);
    let last = grid.split(below, Split::Right).unwrap_or(session);
    grid.open_kind(last, SlotKind::Accounts);
    grid
}

#[test]
fn grid_model_starts_as_one_session_slot() {
    let grid = GridModel::new();
    assert_eq!(kinds(&grid), vec![SlotKind::Session]);
    assert_eq!(grid.preset(), Some(Preset::OneUp));
    assert_eq!(grid.active_kind(), SlotKind::Session);
    assert_eq!(grid.maximized(), None);
}

#[test]
fn grid_model_refuses_a_fourth_column() {
    let mut grid = GridModel::new();
    let first = grid.active();
    assert!(grid.split(first, Split::Right).is_some());
    assert!(grid.split(first, Split::Right).is_some());
    assert_eq!(grid.columns().len(), 3);
    assert!(!grid.can_split(first, Split::Right));
    assert_eq!(grid.split(first, Split::Right), None);
    assert_eq!(grid.columns().len(), 3);
}

#[test]
fn grid_model_refuses_a_third_row() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = grid.split(first, Split::Down);
    assert!(second.is_some());
    assert!(!grid.can_split(first, Split::Down));
    assert_eq!(grid.split(first, Split::Down), None);
    assert_eq!(grid.columns()[0].rows.len(), 2);
    // Another column still has room for its own rows.
    assert!(grid.can_split(first, Split::Right));
}

#[test]
fn grid_model_split_makes_an_active_empty_slot_and_restores_a_maximized_one() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = grid.split(first, Split::Right).unwrap_or(first);
    assert_eq!(grid.slot(second).map(|s| s.kind), Some(SlotKind::Empty));
    assert_eq!(active_id(&grid), second);
    assert!(grid.toggle_maximize(first));
    let third = grid.split(first, Split::Down).unwrap_or(first);
    assert_eq!(grid.maximized(), None);
    assert_eq!(active_id(&grid), third);
}

#[test]
fn grid_model_last_slot_is_not_closed_it_becomes_empty() {
    let mut grid = GridModel::new();
    let only = grid.active();
    assert!(grid.can_close(only));
    assert!(grid.close(only));
    assert_eq!(kinds(&grid), vec![SlotKind::Empty]);
    assert_eq!(grid.active(), only);
    assert!(!grid.can_close(only));
    assert!(!grid.close(only));
    assert_eq!(kinds(&grid), vec![SlotKind::Empty]);
}

#[test]
fn grid_model_close_hands_the_active_slot_to_the_one_before() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = grid.split(first, Split::Right).unwrap_or(first);
    let third = grid.split(second, Split::Right).unwrap_or(first);
    assert!(grid.close(third));
    assert_eq!(grid.active(), second);
    assert!(grid.close(first));
    assert_eq!(grid.active(), second);
    assert_eq!(grid.columns().len(), 1);
}

#[test]
fn grid_model_closing_the_maximized_slot_restores_the_grid() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = grid.split(first, Split::Right).unwrap_or(first);
    assert!(grid.toggle_maximize(second));
    assert_eq!(grid.maximized(), Some(second));
    assert!(grid.close(second));
    assert_eq!(grid.maximized(), None);
    assert_eq!(grid.active(), first);
    assert_eq!(grid.slots().len(), 1);
}

#[test]
fn grid_model_maximize_follows_focus_and_a_lone_slot_has_nothing_to_maximize() {
    let mut grid = GridModel::new();
    let first = grid.active();
    assert!(!grid.can_maximize(first));
    let second = grid.split(first, Split::Right).unwrap_or(first);
    assert!(grid.toggle_maximize(first));
    assert!(grid.focus(second));
    assert_eq!(grid.maximized(), Some(second));
    assert!(grid.toggle_maximize(second));
    assert_eq!(grid.maximized(), None);
}

#[test]
fn grid_model_focus_nth_reads_columns_top_to_bottom() {
    let grid = custom();
    let order = kinds(&grid);
    assert_eq!(order, vec![SlotKind::Session, SlotKind::Inbox, SlotKind::Empty, SlotKind::Accounts]);
    let mut grid = grid;
    assert!(grid.focus_nth(2));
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
    assert_eq!(grid.active(), inbox);
    assert_eq!(grid.slots().iter().filter(|s| s.kind == SlotKind::Inbox).count(), 1);
    assert_eq!(grid.open_kind(empty, SlotKind::Vault), Opened::Opened(empty));
    assert_eq!(grid.active_kind(), SlotKind::Vault);
    assert_eq!(grid.open_kind(empty, SlotKind::Empty), Opened::Refused);
}

#[test]
fn grid_model_opening_a_module_replaces_the_target_and_empty_may_repeat() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = grid.split(first, Split::Right).unwrap_or(first);
    let third = grid.split(second, Split::Right).unwrap_or(first);
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Empty, SlotKind::Empty]);
    assert_eq!(grid.open_kind(first, SlotKind::Accounts), Opened::Opened(first));
    assert_eq!(kinds(&grid), vec![SlotKind::Accounts, SlotKind::Empty, SlotKind::Empty]);
    assert!(grid.slot(third).is_some());
}

#[test]
fn grid_model_preset_from_a_custom_layout_keeps_kinds_in_reading_order() {
    let mut grid = custom();
    assert_eq!(grid.preset(), None);
    grid.apply_preset(Preset::TwoByTwo);
    assert_eq!(grid.preset(), Some(Preset::TwoByTwo));
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Inbox, SlotKind::Accounts, SlotKind::Empty]);
    grid.apply_preset(Preset::TwoUp);
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Inbox]);
    grid.apply_preset(Preset::OneUp);
    assert_eq!(kinds(&grid), vec![SlotKind::Session]);
    grid.apply_preset(Preset::TwoByTwo);
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Empty, SlotKind::Empty, SlotKind::Empty]);
    assert!(grid.slot(grid.active()).is_some());
}

#[test]
fn grid_model_preset_restores_a_maximized_slot_and_resets_weights() {
    let mut grid = custom();
    let second = grid.slots()[1].id;
    assert!(grid.toggle_maximize(second));
    assert!(grid.resize_columns(0, 1.3));
    grid.apply_preset(Preset::TwoUp);
    assert_eq!(grid.maximized(), None);
    assert!(grid.columns().iter().all(|c| (c.weight - 1.0).abs() < 1e-6));
}

#[test]
fn grid_model_move_swaps_with_the_neighbour_and_make_main_goes_to_the_first_cell() {
    let mut grid = custom();
    let [session, inbox, empty, accounts] = [0, 1, 2, 3].map(|i| grid.slots()[i].id);
    assert!(!grid.can_move(session, Direction::Left));
    assert!(!grid.can_move(session, Direction::Up));
    assert!(grid.can_move(inbox, Direction::Down));
    assert!(grid.move_slot(inbox, Direction::Down));
    assert_eq!(grid.position(inbox), Some((1, 1)));
    assert_eq!(grid.position(empty), Some((1, 0)));
    // The last column has one row: moving right from row 1 lands on its only cell.
    assert!(grid.move_slot(inbox, Direction::Right));
    assert_eq!(grid.position(inbox), Some((2, 0)));
    assert_eq!(grid.position(accounts), Some((1, 1)));
    assert!(grid.can_make_main(inbox));
    assert!(grid.make_main(inbox));
    assert_eq!(grid.position(inbox), Some((0, 0)));
    assert_eq!(grid.position(session), Some((2, 0)));
    assert!(!grid.can_make_main(inbox));
    assert!(!grid.make_main(inbox));
    assert_eq!(grid.active(), inbox);
}

#[test]
fn grid_model_resize_clamps_so_no_slot_collapses() {
    let mut grid = GridModel::new();
    let first = grid.active();
    grid.split(first, Split::Right);
    let total: f32 = grid.columns().iter().map(|c| c.weight).sum();
    assert!(grid.resize_columns(0, 100.0));
    let [left, right] = [grid.columns()[0].weight, grid.columns()[1].weight];
    assert!((left + right - total).abs() < 1e-5);
    assert!((right - MIN_SHARE * total).abs() < 1e-5);
    assert!(grid.resize_columns(0, -100.0));
    assert!((grid.columns()[0].weight - MIN_SHARE * total).abs() < 1e-5);
    assert!(!grid.resize_columns(0, f32::NAN));
    assert!(!grid.resize_columns(1, 1.0));
}

#[test]
fn grid_model_resize_rows_clamps_and_leaves_other_columns_alone() {
    let mut grid = GridModel::new();
    let first = grid.active();
    grid.split(first, Split::Down);
    grid.split(first, Split::Right);
    assert!(grid.resize_rows(0, 0, 100.0));
    let rows = &grid.columns()[0].rows;
    assert!((rows[1].weight - MIN_SHARE * 2.0).abs() < 1e-5);
    assert!((rows[0].weight + rows[1].weight - 2.0).abs() < 1e-5);
    assert!(!grid.resize_rows(1, 0, 1.0));
    assert!(!grid.resize_rows(9, 0, 1.0));
    assert_eq!(grid.columns()[1].rows[0].weight, 1.0);
}

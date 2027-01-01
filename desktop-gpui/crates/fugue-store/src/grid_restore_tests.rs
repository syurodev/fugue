use super::super::tests::{check, custom};
use super::super::*;
use crate::grid_types::MIN_SHARE;

fn row(kind: SlotKind, session: Option<&str>) -> RowSnapshot {
    RowSnapshot { weight: 1.0, kind, session: session.map(str::to_owned), payload: None }
}

fn column(rows: Vec<RowSnapshot>) -> ColumnSnapshot {
    ColumnSnapshot { weight: 1.0, rows }
}

fn restored(columns: Vec<ColumnSnapshot>, active: usize, maximized: Option<usize>) -> Option<GridModel> {
    let grid = GridModel::restore(GridSnapshot { columns, active, maximized, code: Default::default(), database_workspace: None });
    if let Some(grid) = &grid {
        check(grid);
        assert_eq!(grid.is_consistent(), Ok(()));
    }
    grid
}

#[test]
fn a_snapshot_restores_to_the_same_grid_shape() {
    let mut grid = custom();
    let first = grid.slots()[0].id;
    assert!(grid.set_session(first, "sess-a"));
    grid.resize_columns(0, 0.6);
    let back = restored(grid.snapshot().columns, grid.snapshot().active, grid.snapshot().maximized);
    let back = back.unwrap();
    assert_eq!(back.snapshot(), grid.snapshot());
    assert_eq!(back.shown_sessions(), vec!["sess-a".to_owned()]);
}

#[test]
fn a_session_slot_without_a_session_is_saved_as_an_empty_slot() {
    let mut grid = GridModel::new();
    assert!(grid.set_session(grid.active(), "sess-a"));
    assert_eq!(grid.snapshot().columns[0].rows[0].kind, SlotKind::Session);
    grid.clear_session(grid.active());
    assert_eq!(grid.snapshot().columns[0].rows[0].kind, SlotKind::Empty);
}

#[test]
fn counts_past_the_limits_are_cut_and_empty_columns_dropped() {
    let cols = (0..5)
        .map(|i| column(vec![row(SlotKind::Empty, None), row(SlotKind::Empty, None), row(SlotKind::Session, Some(&format!("s{i}")))]))
        .collect();
    let grid = restored(cols, 0, None).unwrap();
    assert_eq!((grid.columns().len(), grid.columns()[0].rows.len()), (3, 2));
    assert!(restored(vec![column(vec![]), column(vec![])], 0, None).is_none());
    assert!(restored(vec![], 0, None).is_none());
}

#[test]
fn a_kind_open_twice_and_a_session_shown_twice_become_empty() {
    let cols = vec![
        column(vec![row(SlotKind::Inbox, None), row(SlotKind::Inbox, None)]),
        column(vec![row(SlotKind::Session, Some("a")), row(SlotKind::Session, Some("a"))]),
        column(vec![row(SlotKind::Session, None), row(SlotKind::Session, Some(""))]),
    ];
    let grid = restored(cols, 0, None).unwrap();
    let kinds: Vec<_> = grid.slots().iter().map(|s| s.kind).collect();
    assert_eq!(kinds, [SlotKind::Inbox, SlotKind::Empty, SlotKind::Session, SlotKind::Empty, SlotKind::Empty, SlotKind::Empty]);
    assert_eq!(grid.shown_sessions(), vec!["a".to_owned()]);
}

#[test]
fn unusable_weights_become_equal_and_small_shares_are_lifted() {
    for bad in [f32::NAN, f32::INFINITY, -1.0, 0.0] {
        let mut cols = vec![column(vec![row(SlotKind::Empty, None)]), column(vec![row(SlotKind::Inbox, None)])];
        cols[0].weight = bad;
        let grid = restored(cols, 0, None).unwrap();
        assert_eq!((grid.columns()[0].weight, grid.columns()[1].weight), (1.0, 1.0));
    }
    let mut cols = vec![column(vec![row(SlotKind::Empty, None)]), column(vec![row(SlotKind::Inbox, None)])];
    cols[0].weight = 0.001;
    cols[1].weight = 100.0;
    let grid = restored(cols, 0, None).unwrap();
    assert!(grid.columns()[0].weight >= MIN_SHARE * 2.0 - 1e-4);
}

#[test]
fn active_and_maximized_out_of_range_fall_back_and_a_maximized_slot_is_the_active_one() {
    let cols = || vec![column(vec![row(SlotKind::Empty, None)]), column(vec![row(SlotKind::Inbox, None)])];
    let grid = restored(cols(), 9, Some(9)).unwrap();
    assert_eq!((grid.active(), grid.maximized()), (grid.slots()[0].id, None));
    let grid = restored(cols(), 0, Some(1)).unwrap();
    assert_eq!((grid.active(), grid.maximized()), (grid.slots()[1].id, Some(grid.slots()[1].id)));
}

#[test]
fn a_slot_made_after_a_restore_gets_an_id_no_slot_has() {
    let mut grid = restored(vec![column(vec![row(SlotKind::Empty, None)])], 0, None).unwrap();
    let made = grid.split(grid.active(), Split::Right);
    check(&grid);
    assert!(made.is_some());
}

use super::*;
use crate::data_grid_layout::{COL_AUTO, COL_MAX};
use crate::data_grid_select::Pos;
use crate::data_grid_source::SelectionKind;

fn shape(generation: u64, rows: usize, cols: usize) -> Shape {
    let names = (0..cols).map(|i| format!("c{i}")).collect();
    Shape { generation, rows, names, numeric: vec![false; cols], failed: false, held: false }
}

fn synced(rows: usize) -> GridModel {
    let mut model = GridModel::default();
    model.sync(shape(1, rows, 3), |_, _| 100.0);
    model
}
fn pick(model: &mut GridModel, row: usize, col: usize) {
    model.select(Some(Selection::cell(Pos { row, col })));
}

#[test]
fn appended_rows_keep_the_selection_and_the_widths() {
    let mut model = synced(100);
    pick(&mut model, 40, 1);
    model.set_width(0, 300.0);
    let got = model.sync(shape(1, 200, 3), |_, _| 500.0);
    assert_eq!(got, Synced { replaced: false, reselected: false });
    assert_eq!(model.widths(), [300.0, 100.0, 100.0], "not measured again");
    assert_eq!(model.rect().unwrap().rows, 40..41);
}

#[test]
fn replaced_rows_start_over_but_keep_a_width_the_user_set_for_the_same_columns() {
    let mut model = synced(100);
    pick(&mut model, 40, 1);
    model.set_width(0, 300.0);
    let got = model.sync(shape(2, 100, 3), |_, _| 150.0);
    assert_eq!(got, Synced { replaced: true, reselected: true });
    assert_eq!(model.selection(), None);
    assert_eq!(model.widths(), [300.0, 150.0, 150.0]);
    // Other columns: every width is new.
    model.sync(shape(3, 100, 2), |_, _| 90.0);
    assert_eq!(model.widths(), [90.0, 90.0]);
}

#[test]
fn widths_grow_with_the_first_fifty_rows_and_never_shrink() {
    let mut model = GridModel::default();
    let mut asked = Vec::new();
    model.sync(shape(1, 0, 2), |_, rows| {
        asked.push(rows);
        70.0
    });
    assert_eq!((model.widths(), asked.last().unwrap()), (&[70.0, 70.0][..], &(0..0)), "from the header alone");
    model.set_width(1, 500.0);
    model.sync(shape(1, 20, 2), |_, rows| {
        assert_eq!(rows, 0..20);
        200.0
    });
    assert_eq!(model.widths(), [200.0, 500.0], "the user's column is left");
    // A later row that needs less takes nothing away; one that needs more is seen, once.
    model.sync(shape(1, 40, 2), |_, rows| {
        assert_eq!(rows, 20..40);
        80.0
    });
    assert_eq!(model.widths(), [200.0, 500.0]);
    model.sync(shape(1, 400, 2), |_, rows| {
        assert_eq!(rows, 40..50);
        250.0
    });
    assert_eq!(model.widths(), [250.0, 500.0]);
    model.sync(shape(1, 900, 2), |_, _| unreachable!("fifty rows were seen"));
}

#[test]
fn no_column_moves_while_the_pointer_is_held() {
    let mut model = synced(10);
    model.sync(Shape { held: true, ..shape(1, 30, 3) }, |_, _| unreachable!("held"));
    assert_eq!((model.widths(), model.unsampled()), (&[100.0, 100.0, 100.0][..], true));
    model.sync(shape(1, 30, 3), |_, _| 150.0);
    assert_eq!((model.widths(), model.unsampled()), (&[150.0, 150.0, 150.0][..], false));
}

#[test]
fn a_long_value_alone_does_not_take_the_window() {
    let mut model = GridModel::default();
    model.sync(shape(1, 10, 2), |_, _| 5_000.0);
    assert_eq!(model.widths(), [COL_AUTO, COL_AUTO]);
    model.set_width(0, 5_000.0);
    assert_eq!(model.widths(), [COL_MAX, COL_AUTO]);
}

#[test]
fn a_width_is_clamped_and_moves_what_is_after_it() {
    let mut model = synced(10);
    model.set_width(1, 5_000.0);
    assert_eq!(model.offsets(), [0.0, 100.0, 740.0, 840.0]);
    model.set_width(9, 100.0);
}

#[test]
fn rows_that_go_take_the_selection_with_them() {
    let mut model = synced(100);
    model.select(Some(Selection { mode: SelectionKind::Cells, anchor: Pos { row: 5, col: 0 }, focus: Pos { row: 80, col: 2 } }));
    let got = model.sync(shape(1, 10, 3), |_, _| 100.0);
    assert_eq!(got, Synced { replaced: false, reselected: true });
    assert_eq!(model.rect().unwrap().rows, 5..10);
    model.sync(shape(1, 0, 3), |_, _| 100.0);
    assert_eq!(model.selection(), None);
}

#[test]
fn the_next_page_is_asked_for_once_for_a_number_of_rows() {
    let mut model = synced(500);
    assert!(!model.near_end(30));
    assert!(!model.near_end(500 - NEAR_END - 1));
    assert!(model.near_end(500 - NEAR_END));
    assert!(!model.near_end(500), "asked already");
    model.sync(shape(1, 1_000, 3), |_, _| 100.0);
    assert!(!model.near_end(500));
    assert!(model.near_end(1_000));
    // Another result asks again at the same number of rows.
    model.sync(shape(2, 1_000, 3), |_, _| 100.0);
    assert!(model.near_end(1_000));
    assert!(!synced(0).near_end(0), "the first page is not a next page");
}

#[test]
fn a_failed_load_and_rows_that_went_are_asked_for_again() {
    let mut model = synced(500);
    assert!(model.near_end(500));
    model.sync(Shape { failed: true, ..shape(1, 500, 3) }, |_, _| 100.0);
    model.sync(shape(1, 500, 3), |_, _| 100.0);
    assert!(model.near_end(500), "after a failure");
    // A page that came back empty ends it.
    model.sync(shape(1, 500, 3), |_, _| 100.0);
    assert!(!model.near_end(500));
    model.sync(shape(1, 40, 3), |_, _| 100.0);
    model.sync(shape(1, 500, 3), |_, _| 100.0);
    assert!(model.near_end(500), "the rows went and came back");
}

#[test]
fn rows_appended_where_others_went_are_seen_by_the_widths() {
    let mut model = synced(30);
    model.sync(shape(1, 20, 3), |_, _| unreachable!("nothing new"));
    let mut asked = Vec::new();
    model.sync(shape(1, 25, 3), |_, rows| {
        asked.push(rows);
        150.0
    });
    assert_eq!(asked, [20..25, 20..25, 20..25]);
    assert_eq!(model.widths(), [150.0; 3]);
}

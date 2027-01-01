use super::*;
use crate::data_grid_select::{Mode, Pos};

fn names(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("c{i}")).collect()
}

fn synced(rows: usize) -> GridModel {
    let mut model = GridModel::default();
    model.sync(1, rows, names(3), |_| 100.0);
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
    let got = model.sync(1, 200, names(3), |_| 500.0);
    assert_eq!(got, Synced { replaced: false, reselected: false });
    assert_eq!(model.widths(), [300.0, 100.0, 100.0], "not measured again");
    assert_eq!(model.rect().unwrap().rows, 40..41);
}

#[test]
fn replaced_rows_start_over_but_keep_a_width_the_user_set_for_the_same_columns() {
    let mut model = synced(100);
    pick(&mut model, 40, 1);
    model.set_width(0, 300.0);
    let got = model.sync(2, 100, names(3), |_| 150.0);
    assert_eq!(got, Synced { replaced: true, reselected: true });
    assert_eq!(model.selection(), None);
    assert_eq!(model.widths(), [300.0, 150.0, 150.0]);
    // Other columns: every width is new.
    model.sync(3, 100, names(2), |_| 90.0);
    assert_eq!(model.widths(), [90.0, 90.0]);
}

#[test]
fn widths_are_measured_again_when_the_first_rows_arrive() {
    let mut model = GridModel::default();
    model.sync(1, 0, names(2), |_| 70.0);
    assert_eq!(model.widths(), [70.0, 70.0], "from the header alone");
    model.sync(1, 20, names(2), |_| 200.0);
    assert_eq!(model.widths(), [200.0, 200.0]);
    model.sync(1, 40, names(2), |_| 400.0);
    assert_eq!(model.widths(), [200.0, 200.0]);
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
    model.select(Some(Selection { mode: Mode::Cells, anchor: Pos { row: 5, col: 0 }, focus: Pos { row: 80, col: 2 } }));
    let got = model.sync(1, 10, names(3), |_| 100.0);
    assert_eq!(got, Synced { replaced: false, reselected: true });
    assert_eq!(model.rect().unwrap().rows, 5..10);
    model.sync(1, 0, names(3), |_| 100.0);
    assert_eq!(model.selection(), None);
}

#[test]
fn the_next_page_is_asked_for_once_for_a_number_of_rows() {
    let mut model = synced(500);
    assert!(!model.near_end(30));
    assert!(!model.near_end(500 - NEAR_END - 1));
    assert!(model.near_end(500 - NEAR_END));
    assert!(!model.near_end(500), "asked already");
    model.sync(1, 1_000, names(3), |_| 100.0);
    assert!(!model.near_end(500));
    assert!(model.near_end(1_000));
    // Another result asks again at the same number of rows.
    model.sync(2, 1_000, names(3), |_| 100.0);
    assert!(model.near_end(1_000));
    assert!(!synced(0).near_end(0), "the first page is not a next page");
}

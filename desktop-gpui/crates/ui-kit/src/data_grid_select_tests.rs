use super::*;
use crate::data_grid_source::GridRect;

const ROWS: usize = 100;
const COLS: usize = 10;

fn at(row: usize, col: usize) -> Pos {
    Pos { row, col }
}

fn rect(s: Selection) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
    let r = s.rect(ROWS, COLS).unwrap();
    (r.rows, r.cols)
}

fn moved(from: Selection, by: Move, extend: bool) -> Selection {
    Selection::moved(Some(from), by, extend, at(0, 0), ROWS, COLS, 20).unwrap()
}

#[test]
fn a_press_takes_one_cell_and_shift_runs_from_the_old_anchor() {
    let first = Selection::press(None, Mode::Cells, at(5, 4), true);
    assert_eq!(rect(first), (5..6, 4..5), "nothing to extend from");
    let back = Selection::press(Some(first), Mode::Cells, at(2, 7), true);
    assert_eq!(rect(back), (2..6, 4..8));
    let anew = Selection::press(Some(back), Mode::Cells, at(9, 1), false);
    assert_eq!(rect(anew), (9..10, 1..2));
}

#[test]
fn a_row_number_takes_the_row_and_a_header_the_column() {
    let row = Selection::press(None, Mode::Rows, at(3, 2), false);
    assert_eq!(rect(row), (3..4, 0..COLS));
    assert_eq!(rect(Selection::press(Some(row), Mode::Rows, at(6, 0), true)), (3..7, 0..COLS));
    let col = Selection::press(None, Mode::Cols, at(0, 2), false);
    assert_eq!(rect(col), (0..ROWS, 2..3));
    assert_eq!(rect(Selection::press(Some(col), Mode::Cols, at(0, 1), true)), (0..ROWS, 1..3));
    assert_eq!(rect(Selection::all(Some(col), at(7, 7))), (0..ROWS, 0..COLS));
    assert_eq!(Selection::all(Some(col), at(7, 7)).focus, col.focus, "the keyboard stays where it was");
    let first = Selection::all(None, at(30, 2));
    assert_eq!((first.focus, moved(first, Move::Down, false).focus), (at(30, 2), at(31, 2)), "not back to the top");
}

#[test]
fn an_empty_grid_has_nothing_to_cover_and_a_smaller_one_keeps_what_fits() {
    let s = Selection::press(None, Mode::Cells, at(50, 8), false);
    assert_eq!(s.rect(0, COLS), None);
    assert_eq!(s.rect(ROWS, 0), None);
    assert_eq!(s.clamped(10, 3).unwrap().focus, at(9, 2));
    assert_eq!(s.clamped(0, 3), None);
}

#[test]
fn keys_move_by_a_cell_a_page_and_to_the_edges() {
    let from = Selection::cell(at(30, 5));
    for (by, to) in [
        (Move::Up, at(29, 5)),
        (Move::Down, at(31, 5)),
        (Move::Left, at(30, 4)),
        (Move::Right, at(30, 6)),
        (Move::PageUp, at(10, 5)),
        (Move::PageDown, at(50, 5)),
        (Move::RowStart, at(30, 0)),
        (Move::RowEnd, at(30, 9)),
        (Move::Top, at(0, 5)),
        (Move::Bottom, at(99, 5)),
        (Move::First, at(0, 0)),
        (Move::Last, at(99, 9)),
    ] {
        assert_eq!(moved(from, by, false), Selection::cell(to), "{by:?}");
        let extended = moved(from, by, true);
        assert_eq!((extended.anchor, extended.focus), (at(30, 5), to), "shift {by:?}");
    }
}

#[test]
fn keys_stop_at_the_ends() {
    assert_eq!(moved(Selection::cell(at(0, 0)), Move::Up, false).focus, at(0, 0));
    assert_eq!(moved(Selection::cell(at(0, 0)), Move::PageUp, false).focus, at(0, 0));
    assert_eq!(moved(Selection::cell(at(99, 9)), Move::Right, false).focus, at(99, 9));
    assert_eq!(moved(Selection::cell(at(95, 0)), Move::PageDown, false).focus, at(99, 0));
}

#[test]
fn the_first_key_takes_the_first_cell_in_view() {
    let got = Selection::moved(None, Move::Down, false, at(12, 3), ROWS, COLS, 20).unwrap();
    assert_eq!(got, Selection::cell(at(12, 3)));
    assert_eq!(Selection::moved(None, Move::Down, false, at(0, 0), 0, COLS, 20), None);
}

#[test]
fn shift_grows_rows_only_down_and_columns_only_sideways() {
    let row = Selection::press(None, Mode::Rows, at(4, 0), false);
    assert_eq!(rect(moved(row, Move::Down, true)), (4..6, 0..COLS));
    assert_eq!(rect(moved(row, Move::Right, true)), (4..5, 0..COLS));
    let col = Selection::press(None, Mode::Cols, at(0, 4), false);
    assert_eq!(rect(moved(col, Move::Right, true)), (0..ROWS, 4..6));
    assert_eq!(rect(moved(col, Move::Down, true)), (0..ROWS, 4..5));
    // Without Shift a key leaves the row for one cell.
    assert_eq!(moved(row, Move::Down, false), Selection::cell(at(5, 0)));
}

#[test]
fn shift_after_select_all_starts_a_range_at_the_cursor() {
    let all = Selection::all(Some(Selection::cell(at(3, 3))), at(0, 0));
    assert_eq!(rect(moved(all, Move::Down, true)), (3..5, 3..4));
}

#[test]
fn a_rectangle_from_a_module_is_read_as_the_selection_it_covers() {
    let of = |rows: std::ops::Range<usize>, cols: std::ops::Range<usize>| Selection::of(&GridRect { rows, cols }, ROWS, COLS);
    assert_eq!(of(2..5, 1..3).map(|s| (s.mode, s.anchor, s.focus)), Some((Mode::Cells, at(2, 1), at(4, 2))));
    assert_eq!(of(2..5, 0..COLS).map(|s| s.mode), Some(Mode::Rows));
    assert_eq!(of(0..ROWS, 1..3).map(|s| s.mode), Some(Mode::Cols));
    assert_eq!(of(0..usize::MAX, 0..usize::MAX).map(|s| s.mode), Some(Mode::All));
    assert_eq!(of(90..200, 8..20).map(rect), Some((90..ROWS, 8..COLS)), "kept inside");
    assert_eq!((of(3..3, 0..1), of(ROWS..ROWS + 1, 0..1), of(0..1, COLS..COLS + 1)), (None, None, None));
}

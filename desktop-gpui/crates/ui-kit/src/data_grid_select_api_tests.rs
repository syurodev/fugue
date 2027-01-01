//! What a module asks of the selection: when it is taken, and what is read back.

use super::*;
use crate::{GridRect, GridSelection, SelectionKind};

fn of(kind: SelectionKind, rows: std::ops::Range<usize>, cols: std::ops::Range<usize>) -> GridSelection {
    GridSelection { kind, rect: GridRect { rows, cols } }
}

fn set(bench: &mut Bench, selection: Option<GridSelection>) {
    bench.grid.update(bench.cx, |grid, cx| grid.set_selection(selection, cx));
    bench.frame();
}

fn selected(bench: &mut Bench) -> Option<GridSelection> {
    bench.grid.read_with(bench.cx, |grid, _| grid.selected())
}

#[gpui::test]
fn a_module_sets_clears_and_shows_a_selection(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    bench.took();
    let cells = of(SelectionKind::Cells, 40_000..40_001, 60..62);
    let asked = cells.clone();
    bench.grid.update(bench.cx, |grid, cx| {
        grid.set_selection(Some(asked), cx);
        grid.reveal(Some(40_000), Some(61), cx);
    });
    assert_eq!(selected(&mut bench), Some(cells.clone()), "given back at once");
    bench.frame();
    assert_eq!(selected(&mut bench), Some(cells.clone()));
    assert_eq!(bench.took(), [GridEvent::Selected(Some(cells.rect))]);
    let (g, (left, width), y) = (bench.geometry(), bench.column(61), bench.row_y(40_000));
    assert!(left >= g.number_w && left + width <= g.width && y > g.header_h && y < g.height, "{left} {y}");
    set(&mut bench, None);
    assert_eq!(selected(&mut bench), None);
    assert_eq!(bench.took(), [GridEvent::Selected(None)]);
}

#[gpui::test]
fn a_selection_set_with_new_rows_waits_for_them(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 10, ..Page::default() });
    // A row appended and selected in one breath.
    let (page, grid) = (bench.page.clone(), bench.grid.clone());
    bench.cx.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.rows = 11;
            cx.notify();
        });
        grid.update(cx, |grid, cx| grid.set_selection(Some(of(SelectionKind::Rows, 10..11, 0..0)), cx));
    });
    bench.frame();
    assert_eq!(bench.rect(), Some((10..11, 0..100)));
    // A new result with the old selection put back, as after a sort.
    let old = selected(&mut bench);
    bench.cx.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.generation += 1;
            cx.notify();
        });
        grid.update(cx, |grid, cx| grid.set_selection(old.clone(), cx));
    });
    bench.frame();
    assert_eq!(selected(&mut bench), old);
}

#[gpui::test]
fn the_kind_is_the_one_asked_for_and_setting_what_is_read_changes_nothing(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 1, ..Page::default() });
    // The keyboard is on the grid.
    let first = bench.cell(0, 0);
    bench.click(first, Modifiers::default());
    set(&mut bench, Some(of(SelectionKind::Cells, 0..1, 2..3)));
    assert_eq!(selected(&mut bench).map(|s| s.kind), Some(SelectionKind::Cells), "one row, but not the column");
    bench.took();
    bench.keys("enter");
    assert_eq!(bench.took(), [GridEvent::Activate { row: 0, col: 2 }]);
    bench.change(|page| page.rows = 5);
    assert_eq!(bench.rect(), Some((0..1, 2..3)), "and it does not take the new rows");

    // A range made from its far corner keeps its ends.
    let (from, to) = (bench.cell(3, 3), bench.cell(1, 1));
    bench.click(from, Modifiers::default());
    bench.click(to, Modifiers::shift());
    bench.took();
    let read = selected(&mut bench);
    set(&mut bench, read.clone());
    assert_eq!((selected(&mut bench), bench.took()), (read, Vec::new()));
    bench.keys("shift-up");
    assert_eq!(bench.rect(), Some((0..4, 1..4)), "the keyboard is still where it was");
    for kind in [SelectionKind::Rows, SelectionKind::Columns, SelectionKind::All] {
        set(&mut bench, Some(of(kind, 1..2, 1..2)));
        let read = selected(&mut bench);
        bench.took();
        set(&mut bench, read.clone());
        assert_eq!((selected(&mut bench).map(|s| s.kind), bench.took()), (Some(kind), Vec::new()));
    }
}

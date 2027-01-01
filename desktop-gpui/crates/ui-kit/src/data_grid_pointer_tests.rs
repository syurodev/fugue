//! Presses on the drawn grid: cells, row numbers, headers, sort marks, edges, scrollbars.

use super::*;

#[gpui::test]
fn a_press_a_shift_press_and_a_drag_select_cells(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let at = bench.cell(1, 1);
    bench.click(at, Modifiers::default());
    assert_eq!(bench.rect(), Some((1..2, 1..2)));
    let at = bench.cell(3, 2);
    bench.click(at, Modifiers::shift());
    assert_eq!(bench.rect(), Some((1..4, 1..3)));
    let (from, to) = (bench.cell(5, 2), bench.cell(2, 0));
    bench.took();
    bench.drag(from, to);
    bench.release(to);
    assert_eq!(bench.rect(), Some((2..6, 0..3)));
    assert!(matches!(bench.took().last(), Some(GridEvent::Selected(Some(r))) if r.rows == (2..6) && r.cols == (0..3)));
    // Released: the pointer moves and selects nothing more.
    let far = bench.cell(8, 3);
    bench.cx.simulate_mouse_move(far, MouseButton::Left, Modifiers::default());
    bench.frame();
    assert_eq!(bench.rect(), Some((2..6, 0..3)));
}

#[gpui::test]
fn a_row_number_a_header_and_its_sort_mark_are_three_targets(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let y = bench.row_y(2);
    let at = bench.point(10.0, y);
    bench.click(at, Modifiers::default());
    assert_eq!(bench.rect(), Some((2..3, 0..100)));
    let (left, width) = bench.column(1);
    let header = bench.point(left + 10.0, 10.0);
    bench.click(header, Modifiers::default());
    assert_eq!(bench.rect(), Some((0..50_000, 1..2)));
    let (next, _) = bench.column(2);
    let shift = bench.point(next + 10.0, 10.0);
    bench.click(shift, Modifiers::shift());
    assert_eq!(bench.rect(), Some((0..50_000, 1..3)));
    bench.took();
    let sort = bench.point(left + width - 12.0, 20.0);
    bench.click(sort, Modifiers::default());
    assert_eq!(bench.took(), [GridEvent::Sort { col: 1 }], "nothing else is pressed");
    assert_eq!(bench.rect(), Some((0..50_000, 1..3)));
    let corner = bench.point(10.0, 10.0);
    bench.click(corner, Modifiers::default());
    assert_eq!(bench.rect(), Some((0..50_000, 0..100)));
}

#[gpui::test]
fn cells_are_activated_and_asked_for_their_menu(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let at = bench.cell(1, 1);
    bench.double_click(at);
    assert!(bench.took().contains(&GridEvent::Activate { row: 1, col: 1 }));
    bench.keys("enter");
    assert_eq!(bench.took(), [GridEvent::Activate { row: 1, col: 1 }]);
    // Outside the selection a right press takes the cell first; inside it keeps what is selected.
    let other = bench.cell(4, 2);
    bench.cx.simulate_mouse_down(other, MouseButton::Right, Modifiers::default());
    bench.frame();
    assert_eq!(bench.rect(), Some((4..5, 2..3)));
    assert!(bench.took().contains(&GridEvent::Menu { row: 4, col: 2, at: other }));
    bench.keys("shift-up");
    let inside = bench.cell(4, 2);
    bench.cx.simulate_mouse_down(inside, MouseButton::Right, Modifiers::default());
    bench.frame();
    assert_eq!(bench.rect(), Some((3..5, 2..3)));
    bench.took();
    bench.keys("shift-f10");
    let events = bench.took();
    let [GridEvent::Menu { row: 3, col: 2, at }] = events.as_slice() else { panic!("{events:?}") };
    let (top, under) = (bench.cell(3, 2), bench.geometry().row_h);
    assert!((at.y - top.y).as_f32() > 0.0 && (at.y - top.y).as_f32() <= under, "under the cell: {at:?} {top:?}");
    bench.keys("ctrl-space enter");
    assert!(bench.took().contains(&GridEvent::Sort { col: 2 }), "the keyboard sorts a selected column");
}

#[gpui::test]
fn a_column_resizes_by_its_edge_and_a_double_press_fits_it(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let (left, width) = bench.column(0);
    let edge = bench.point(left + width - 1.0, 10.0);
    let to = bench.point(left + width - 1.0 + 120.0, 200.0);
    bench.drag(edge, to);
    bench.release(to);
    assert_eq!(bench.column(0).1, width + 120.0);
    assert_eq!(bench.rect(), None, "an edge selects nothing");
    bench.change(|page| page.rows += 10);
    assert_eq!(bench.column(0).1, width + 120.0, "kept as rows are appended");
    let edge = bench.point(left + width + 120.0 + 1.0, 10.0);
    bench.double_click(edge);
    assert!((bench.column(0).1 - width).abs() <= 8.0, "{} {width}", bench.column(0).1);
}

/// The edge's grab zone lies over the sort mark, and the mark moves with the edge: the release lands on it again.
#[gpui::test]
fn a_resize_that_starts_over_the_sort_mark_does_not_sort(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let (left, width) = bench.column(0);
    let edge = bench.point(left + width - 2.0, 10.0);
    let to = bench.point(left + width + 60.0, 10.0);
    bench.took();
    bench.drag(edge, to);
    bench.release(to);
    assert_eq!(bench.column(0).1, width + 62.0);
    assert_eq!(bench.took(), []);
    // The mark still sorts on its own press afterwards.
    let sort = bench.point(left + width + 62.0 - 12.0, 10.0);
    bench.click(sort, Modifiers::default());
    assert_eq!(bench.took(), [GridEvent::Sort { col: 0 }]);
}

#[gpui::test]
fn a_press_on_a_scrollbar_selects_nothing(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let g = bench.geometry();
    let thumb = bench.point(g.width - 5.0, g.header_h + 10.0);
    let down = bench.point(g.width - 5.0, g.header_h + 200.0);
    bench.drag(thumb, down);
    bench.release(down);
    assert!(bench.scroll().1 > 1_000.0, "{:?}", bench.scroll());
    assert_eq!(bench.rect(), None);
    let across = bench.point(g.number_w + 10.0, g.height - 5.0);
    let along = bench.point(g.number_w + 200.0, g.height - 5.0);
    bench.drag(across, along);
    bench.release(along);
    assert!(bench.scroll().0 > 300.0, "{:?}", bench.scroll());
    assert_eq!(bench.rect(), None);
}

#[gpui::test]
fn a_column_of_numbers_has_its_sort_mark_at_the_left(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { numeric: Some(0), ..Page::default() });
    let (left, width) = bench.column(0);
    let mark = bench.point(left + 12.0, 20.0);
    bench.took();
    bench.click(mark, Modifiers::default());
    assert_eq!(bench.took(), [GridEvent::Sort { col: 0 }]);
    assert_eq!(bench.rect(), None);
    let beside = bench.point(left + width - 12.0, 20.0);
    bench.click(beside, Modifiers::default());
    assert_eq!(bench.rect(), Some((0..50_000, 0..1)), "where the mark would be stands the header");
}

#[gpui::test]
fn a_right_press_on_a_row_number_keeps_the_rows_it_is_in_wherever_the_view_stands(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let first = bench.row_y(2);
    let first = bench.point(10.0, first);
    bench.click(first, Modifiers::default());
    let last = bench.row_y(4);
    let last = bench.point(10.0, last);
    bench.click(last, Modifiers::shift());
    // Sideways, so that the first column in view is not one the press began with.
    bench.wheel(1_500.0, 0.0);
    let inside = bench.row_y(3);
    let inside = bench.point(10.0, inside);
    bench.took();
    bench.cx.simulate_mouse_down(inside, MouseButton::Right, Modifiers::default());
    bench.frame();
    assert_eq!(bench.rect(), Some((2..5, 0..100)));
    assert!(matches!(bench.took().as_slice(), [GridEvent::Menu { row: 3, .. }]));
    // A range of cells is not the row: the press takes the row.
    bench.wheel(-1e6, 0.0);
    let cell = bench.cell(3, 0);
    bench.click(cell, Modifiers::default());
    bench.cx.simulate_mouse_down(inside, MouseButton::Right, Modifiers::default());
    bench.frame();
    assert_eq!(bench.rect(), Some((3..4, 0..100)));
}

#[gpui::test]
fn the_wheel_moves_one_axis_and_shift_turns_it_sideways(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    bench.wheel(10.0, 200.0);
    assert_eq!(bench.scroll(), (0.0, 200.0), "the larger axis alone");
    bench.wheel(300.0, 20.0);
    assert_eq!(bench.scroll(), (300.0, 200.0));
    let position = bench.point(200.0, 200.0);
    let delta = ScrollDelta::Pixels(point(crate::screen_px(0.0), crate::screen_px(-50.0)));
    bench.cx.simulate_event(ScrollEvent { position, delta, modifiers: Modifiers::shift(), ..Default::default() });
    bench.frame();
    assert_eq!(bench.scroll(), (350.0, 200.0));
}

#[gpui::test]
fn with_no_rows_the_headers_are_scrolled_by_their_bar(cx: &mut TestAppContext) {
    for status in [GridStatus::Ready, GridStatus::Loading, GridStatus::Failed("no".into())] {
        let mut cx = cx.clone();
        let mut bench = open(&mut cx, Page { rows: 0, status, ..Page::default() });
        let g = bench.geometry();
        let across = bench.point(g.number_w + 10.0, g.height - 5.0);
        let along = bench.point(g.number_w + 200.0, g.height - 5.0);
        bench.drag(across, along);
        bench.release(along);
        assert!(bench.scroll().0 > 300.0, "{:?}", bench.scroll());
    }
}

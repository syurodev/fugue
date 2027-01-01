//! What a frame asks the source for and where it puts it: virtual rows and columns, new and gone rows, the text size,
//! far rows, what a module asks of the view.

use super::*;

#[gpui::test]
fn only_the_cells_in_view_are_asked_for(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let (rows, cols, asked) = bench.asked();
    assert_eq!(asked, rows.len() * cols.len(), "each cell in view once");
    assert!(rows.len() <= 14 && cols.len() <= 12 && rows[0] == 0 && cols[0] == 0, "{rows:?} {cols:?}");
    bench.wheel(0.0, 500_000.0);
    bench.wheel(3_000.0, 0.0);
    let (rows, cols, asked) = bench.asked();
    assert_eq!(asked, rows.len() * cols.len());
    assert!(rows.len() <= 14 && rows[0] > 17_000, "{rows:?}");
    assert!(cols.len() <= 12 && cols[0] > 20, "{cols:?}");
    bench.wheel(1e9, 0.0);
    bench.wheel(0.0, 1e9);
    let (rows, cols, _) = bench.asked();
    assert_eq!((rows.last(), cols.last()), (Some(&49_999), Some(&99)));
}

#[gpui::test]
fn the_next_page_is_asked_for_once_and_appending_keeps_the_place(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 500, ..Page::default() });
    assert!(!bench.took().contains(&GridEvent::NearEnd));
    bench.wheel(0.0, 1e9);
    bench.wheel(0.0, -20.0);
    bench.wheel(0.0, 20.0);
    assert_eq!(bench.took().iter().filter(|e| **e == GridEvent::NearEnd).count(), 1);
    let at = bench.cell(499, 1);
    bench.click(at, Modifiers::default());
    let scroll = bench.scroll();
    bench.took();
    bench.change(|page| page.rows = 1_000);
    assert_eq!((bench.scroll(), bench.rect()), (scroll, Some((499..500, 1..2))));
    assert_eq!(bench.took(), [], "selection the same, and far from the new end");
    bench.wheel(0.0, 1e9);
    assert_eq!(bench.took(), [GridEvent::NearEnd]);
}

#[gpui::test]
fn replacing_the_rows_goes_back_to_the_start(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let at = bench.cell(2, 2);
    bench.click(at, Modifiers::default());
    bench.wheel(0.0, 2_000.0);
    bench.wheel(900.0, 0.0);
    bench.took();
    bench.change(|page| page.generation = 1);
    assert_eq!((bench.scroll(), bench.rect()), ((0.0, 0.0), None));
    assert_eq!(bench.took(), [GridEvent::Selected(None)]);
}

#[gpui::test]
fn a_page_shorter_than_the_view_asks_for_the_next_one_and_again_after_a_failure(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 5, ..Page::default() });
    let asked = |bench: &mut Bench| bench.took().iter().filter(|e| **e == GridEvent::NearEnd).count();
    assert_eq!(asked(&mut bench), 1);
    bench.change(|_| {});
    assert_eq!(asked(&mut bench), 0, "an empty page ends the asking");
    bench.change(|page| page.status = GridStatus::Failed("no".into()));
    assert_eq!(asked(&mut bench), 0, "not while it has failed");
    bench.change(|page| page.status = GridStatus::Ready);
    assert_eq!(asked(&mut bench), 1);
    bench.change(|page| page.rows = 3);
    assert_eq!(asked(&mut bench), 1, "and after rows went");
}

#[gpui::test]
fn a_new_text_size_keeps_the_rows_and_columns_in_view(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    bench.wheel(0.0, 2_800.0);
    bench.wheel(300.0, 0.0);
    // The factor is one for the whole process, so the grid is told instead that its last frame was at half of it.
    bench.grid.update(bench.cx, |grid, cx| {
        grid.laid_scale = Some(0.5);
        cx.notify();
    });
    bench.frame();
    assert_eq!(bench.scroll(), (600.0, 5_600.0), "row 200 of rows 14 px high is row 200 of rows 28 px high");
}

#[gpui::test]
fn two_million_rows_scroll_by_single_pixels(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 2_000_000, cols: 3, ..Page::default() });
    bench.wheel(0.0, 1e12);
    let end = bench.scroll().1;
    let top = |bench: &mut Bench| bench.cx.debug_bounds("row-1999990").unwrap().origin.y;
    let mut at = top(&mut bench);
    for step in 1..=5 {
        bench.wheel(0.0, -1.0);
        assert_eq!(bench.scroll().1, end - f64::from(step));
        let now = top(&mut bench);
        assert_eq!((now - at).as_f32(), 1.0, "step {step}");
        at = now;
    }
    // Rows stand one row apart, and a press takes the one under it.
    let next = bench.cx.debug_bounds("row-1999991").unwrap().origin.y;
    assert_eq!((next - at).as_f32(), bench.geometry().row_h);
    let cell = bench.cell(1_999_995, 1);
    bench.click(cell, Modifiers::default());
    assert_eq!(bench.rect(), Some((1_999_995..1_999_996, 1..2)));
}

#[gpui::test]
fn rows_and_columns_gone_without_a_word_are_not_asked_for(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    bench.wheel(0.0, 1e9);
    bench.page.update(bench.cx, |page, _| (page.rows, page.cols) = (10, 2));
    let (rows, cols, _) = bench.asked();
    assert!(rows.iter().all(|r| *r < 10) && cols.iter().all(|c| *c < 2), "{rows:?} {cols:?}");
    bench.page.read_with(bench.cx, |page, _| page.asked.borrow_mut().clear());
    bench.grid.update(bench.cx, |grid, cx| {
        grid.fit(1, cx);
        grid.fit(50, cx);
    });
    let asked = bench.page.read_with(bench.cx, |page, _| page.asked.borrow().clone());
    assert!(!asked.is_empty() && asked.iter().all(|(r, c)| *r < 10 && *c < 2), "{asked:?}");
}

#[gpui::test]
fn columns_that_grow_before_the_view_leave_it_in_place(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 10, ..Page::default() });
    bench.wheel(700.0, 0.0);
    let scroll = bench.scroll().0;
    let first = bench.grid.read_with(bench.cx, |grid, _| grid.model.offsets().partition_point(|at| *at <= scroll) - 1);
    assert!(first > 2);
    let (left, width) = bench.column(first);
    bench.change(|page| {
        page.rows = 40;
        page.wide = true;
    });
    assert!(bench.scroll().0 > scroll, "the columns before it grew");
    let (now, grown) = bench.column(first);
    assert!((now - left).abs() < 0.01 && grown > width, "{left} {now} {width} {grown}");
}

#[gpui::test]
fn no_column_grows_between_the_two_presses_of_a_double_press(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 10, ..Page::default() });
    let width = bench.column(0).1;
    let (left, _) = bench.column(0);
    let edge = bench.point(left + width, 10.0);
    bench.click(edge, Modifiers::default());
    bench.change(|page| {
        page.rows = 40;
        page.wide = true;
    });
    assert_eq!(bench.column(0).1, width, "the edge is where it was pressed");
    bench.cx.executor().advance_clock(Duration::from_millis(600));
    bench.frame();
    assert!(bench.column(0).1 > width);
}

#[gpui::test]
fn a_line_about_the_rows_on_show_stays_in_view(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let all = bench.geometry().view().1;
    for status in [GridStatus::Loading, GridStatus::Failed("no".into())] {
        bench.change(|page| page.status = status.clone());
        assert_eq!(bench.geometry().view().1, all - crate::screen_px(40.0).as_f32(), "{status:?} takes its line from the view");
    }
    let retry = bench.cx.debug_bounds("retry").unwrap();
    let g = bench.geometry();
    let bottom = bench.point(0.0, g.height).y;
    assert!(retry.origin.y < bottom && retry.origin.y > bench.point(0.0, g.height - g.foot_h).y - retry.size.height);
    // A press on it is the control's, not a cell's; the last row above it is reached.
    bench.click(retry.center(), Modifiers::default());
    assert_eq!(bench.rect(), None);
    bench.wheel(0.0, 1e12);
    let last = bench.cell(49_999, 0);
    bench.click(last, Modifiers::default());
    assert_eq!(bench.rect(), Some((49_999..50_000, 0..1)));
    // A further page is told of after the last row, and takes nothing from the view.
    bench.change(|page| page.status = GridStatus::FailedMore("no".into()));
    assert_eq!(bench.geometry().view().1, all);
}

#[gpui::test]
fn the_last_pixels_of_the_last_row_are_the_rows(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let g = bench.geometry();
    let low = bench.point(g.number_w + 20.0, g.height - g.foot_h - 2.0);
    bench.click(low, Modifiers::default());
    let row = ((g.height - g.foot_h - 2.0 - g.header_h) / g.row_h) as usize;
    assert_eq!(bench.rect(), Some((row..row + 1, 0..1)), "the sideways bar does not reach up to it");
}

//! Keys on the drawn grid.

use super::*;
use crate::data_grid_layout::{COL_AUTO, COL_MIN};
use crate::GridRect;

#[gpui::test]
fn keys_move_extend_and_bring_the_cursor_into_view(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let at = bench.cell(0, 0);
    bench.click(at, Modifiers::default());
    bench.keys("down right shift-down shift-right");
    assert_eq!(bench.rect(), Some((1..3, 1..3)));
    bench.keys("end");
    assert_eq!(bench.rect(), Some((2..3, 99..100)));
    assert!(bench.scroll().0 > 1_000.0);
    let (left, width) = bench.column(99);
    assert!(left >= 0.0 && left + width <= bench.geometry().width, "{left} {width}");
    bench.keys(&format!("{CMD}-end"));
    assert_eq!(bench.rect(), Some((49_999..50_000, 99..100)));
    let y = bench.row_y(49_999);
    assert!(y < bench.geometry().height, "{y}");
    bench.keys(&format!("{CMD}-home pagedown"));
    let page = bench.rect().unwrap().0.start;
    assert!((5..14).contains(&page), "{page}");
    assert_eq!(bench.scroll().0, 0.0);
    bench.keys(&format!("shift-{CMD}-down"));
    assert_eq!(bench.rect(), Some((page..50_000, 0..1)));
    bench.keys("escape");
    assert_eq!(bench.rect(), None);
    bench.took();
    bench.keys(&format!("{CMD}-a {CMD}-c"));
    let all = GridRect { rows: 0..50_000, cols: 0..100 };
    assert_eq!(bench.took(), [GridEvent::Selected(Some(all.clone())), GridEvent::Copy(all)]);
}

#[gpui::test]
fn the_cursor_is_shown_clear_of_the_scrollbars(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let at = bench.cell(0, 0);
    bench.click(at, Modifiers::default());
    bench.keys(&format!("{CMD}-end"));
    let (g, (left, width), y) = (bench.geometry(), bench.column(99), bench.row_y(49_999));
    assert!(left + width <= g.width - 16.0, "clear of the bar at the right: {left} {width} {g:?}");
    assert!(y + g.row_h / 2.0 <= g.height - g.foot_h, "clear of the bar below: {y} {g:?}");
}

#[gpui::test]
fn everything_taken_with_nothing_selected_leaves_the_keyboard_where_the_view_is(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let at = bench.cell(0, 0);
    bench.click(at, Modifiers::default());
    bench.keys("escape");
    bench.wheel(0.0, 2_800.0);
    bench.keys(&format!("{CMD}-a down"));
    assert_eq!(bench.rect(), Some((101..102, 0..1)));
}

#[gpui::test]
fn selected_columns_are_resized_and_fitted_by_keys(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let (left, width) = bench.column(0);
    let head = bench.point(left + 10.0, 10.0);
    bench.click(head, Modifiers::default());
    bench.keys("shift-right alt-right alt-right");
    assert_eq!((bench.column(0).1, bench.column(1).1), (width + 32.0, width + 32.0));
    assert_eq!(bench.column(2).1, width);
    bench.keys("alt-left");
    assert_eq!(bench.column(0).1, width + 16.0);
    for _ in 0..40 {
        bench.keys("alt-left");
    }
    assert_eq!(bench.column(0).1, COL_MIN);
    bench.keys("alt-enter");
    assert!(bench.column(0).1 > COL_MIN && bench.column(0).1 <= COL_AUTO, "{}", bench.column(0).1);
    // Only columns are resized by keys.
    let cell = bench.cell(1, 0);
    bench.click(cell, Modifiers::default());
    let before = bench.column(0).1;
    bench.keys("alt-right");
    assert_eq!(bench.column(0).1, before);
}

#[gpui::test]
fn keys_the_grid_does_not_use_pass_through_it(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let at = bench.cell(1, 1);
    bench.click(at, Modifiers::default());
    let heard = bench.host.read_with(bench.cx, |host, _| host.heard.clone());
    bench.keys("down shift-right pagedown enter");
    assert_eq!(*heard.borrow(), Vec::<String>::new(), "its own keys stop with it");
    bench.keys(&format!("x tab {CMD}-k alt-left {CMD}-shift-a"));
    assert_eq!(heard.borrow().len(), 5, "{:?}", heard.borrow());
    // Escape is used once, to clear; the next one is for what is around the grid.
    bench.keys("escape");
    assert_eq!(heard.borrow().len(), 5);
    bench.keys("escape");
    assert_eq!(heard.borrow().len(), 6);
}

#[gpui::test]
fn the_last_column_widened_at_the_right_end_stays_wholly_in_view(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let number_w = bench.geometry().number_w;
    let head = bench.point(number_w + 10.0, 10.0);
    bench.click(head, Modifiers::default());
    // To the last column, and the whole of it.
    bench.keys("end ctrl-space");
    assert_eq!(bench.rect().unwrap().1, 99..100);
    for keys in ["alt-right", "alt-enter"] {
        // Narrow first, so that fitting widens too.
        bench.keys("alt-left alt-left alt-left");
        let narrow = bench.column(99).1;
        bench.keys(keys);
        bench.frame();
        let (g, (left, width)) = (bench.geometry(), bench.column(99));
        assert!(width > narrow, "{keys}");
        assert!(left + width <= g.width - 16.0 + 0.01, "{keys}: {left} + {width} of {}", g.width);
    }
}

#[gpui::test]
fn with_no_rows_the_arrows_move_the_headers(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 0, ..Page::default() });
    let number_w = bench.geometry().number_w;
    let head = bench.point(number_w + 10.0, 10.0);
    bench.click(head, Modifiers::default());
    bench.keys("right right");
    assert_eq!(bench.scroll().0, 128.0);
    bench.keys("left");
    assert_eq!(bench.scroll().0, 64.0);
}

#[gpui::test]
fn the_jump_arrow_is_followed_by_ctrl_or_cmd_enter(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { jumps: Some(1), ..Page::default() });
    let at = bench.cell(2, 0);
    bench.click(at, Modifiers::default());
    bench.took();
    // A cell without an arrow has nothing to follow.
    bench.keys(&format!("{CMD}-enter"));
    assert_eq!(bench.took(), []);
    bench.keys("right");
    bench.took();
    bench.keys(&format!("{CMD}-enter"));
    assert_eq!(bench.took(), [GridEvent::Jump { row: 2, col: 1 }]);
    // Enter alone stays what it was.
    bench.keys("enter");
    assert_eq!(bench.took(), [GridEvent::Activate { row: 2, col: 1 }]);
}

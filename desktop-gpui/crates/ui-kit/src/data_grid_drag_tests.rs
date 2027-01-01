//! A drag past the edge, and everything that ends one.

use super::*;

#[gpui::test]
fn a_drag_past_the_edge_scrolls_until_it_is_let_go(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let from = bench.cell(1, 0);
    let below = bench.point(100.0, 460.0);
    bench.drag(from, below);
    for _ in 0..20 {
        bench.cx.executor().advance_clock(Duration::from_millis(16));
        bench.frame();
    }
    let reached = bench.rect().unwrap().0;
    assert!(reached.start == 1 && reached.end > 20 && bench.scroll().1 > 300.0, "{reached:?}");
    bench.release(below);
    let at = bench.scroll().1;
    bench.cx.executor().advance_clock(Duration::from_millis(500));
    bench.frame();
    assert_eq!(bench.scroll().1, at, "nothing scrolls once let go");
}

/// A drag from a cell to below the grid, running.
fn held(bench: &mut Bench) {
    let from = bench.cell(1, 0);
    let below = bench.point(100.0, 460.0);
    bench.drag(from, below);
    bench.wait(3);
    assert!(bench.dragging() && bench.scroll().1 > 0.0);
}

/// Whether the drag is over and nothing scrolls any more.
fn still(bench: &mut Bench) -> bool {
    let at = bench.scroll().1;
    bench.wait(20);
    !bench.dragging() && bench.scroll().1 == at
}

#[gpui::test]
fn a_drag_past_the_right_edge_scrolls_sideways(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let from = bench.cell(1, 0);
    let beyond = bench.point(860.0, 120.0);
    bench.drag(from, beyond);
    bench.wait(20);
    let cols = bench.rect().unwrap().1;
    assert!(bench.scroll().0 > 300.0 && bench.scroll().1 == 0.0 && cols.end > 12, "{cols:?} {:?}", bench.scroll());
}

#[gpui::test]
fn a_drag_ends_when_another_tab_takes_the_grids_place(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    held(&mut bench);
    bench.host.update(bench.cx, |host, cx| {
        host.hidden = true;
        cx.notify();
    });
    bench.wait(40);
    assert!(still(&mut bench));
}

#[gpui::test]
fn a_drag_ends_when_the_grid_is_painted_no_more_and_nothing_else_says_so(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    held(&mut bench);
    bench.grid.update(bench.cx, |grid, _| grid.drag_watch = None);
    bench.host.update(bench.cx, |host, cx| {
        host.hidden = true;
        cx.notify();
    });
    bench.wait(25);
    assert!(bench.dragging(), "half a second has not passed");
    bench.wait(15);
    assert!(still(&mut bench));
}

#[gpui::test]
fn a_drag_ends_when_the_window_is_left_or_the_focus_moves(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    bench.cx.update(|window, _| window.activate_window());
    bench.frame();
    held(&mut bench);
    bench.cx.deactivate_window();
    bench.frame();
    assert!(still(&mut bench), "the release may go to another window");
    bench.release(Point::default());
    bench.cx.update(|window, _| window.activate_window());
    bench.frame();
    bench.wheel(0.0, -1e9);
    held(&mut bench);
    bench.cx.update(|window, cx| {
        let other = cx.focus_handle();
        window.focus(&other, cx);
    });
    bench.frame();
    assert!(still(&mut bench), "the keyboard went elsewhere");
}

#[gpui::test]
fn a_release_ends_a_drag_over_a_control_that_keeps_it(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    bench.host.update(bench.cx, |host, cx| {
        host.covered = true;
        cx.notify();
    });
    bench.frame();
    let from = bench.cell(1, 0);
    let cover = bench.cx.debug_bounds("cover").unwrap();
    let over = point(from.x, cover.origin.y + crate::screen_px(20.0));
    bench.drag(from, over);
    assert!(bench.dragging());
    bench.release(over);
    assert!(!bench.dragging());
}

#[gpui::test]
fn a_drag_with_nothing_further_to_scroll_to_stops_its_timer_until_a_move(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 30, ..Page::default() });
    held(&mut bench);
    bench.wait(30);
    let ticking =
        |bench: &mut Bench| bench.grid.read_with(bench.cx, |grid, _| matches!(grid.drag, Some(Drag::Select { scrolling: Some(_), .. })));
    assert!(bench.dragging() && !ticking(&mut bench), "at the last row");
    let further = bench.point(100.0, 470.0);
    bench.cx.simulate_mouse_move(further, MouseButton::Left, Modifiers::default());
    assert!(ticking(&mut bench));
}

#[gpui::test]
fn a_drag_held_below_goes_on_into_a_page_that_arrives(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 30, ..Page::default() });
    held(&mut bench);
    bench.wait(30);
    let end = bench.scroll().1;
    bench.change(|page| page.rows = 200);
    bench.wait(5);
    let rows = bench.rect().unwrap().0;
    assert!(bench.scroll().1 > end && rows.end > 30, "{end} {:?} {rows:?}", bench.scroll());
}

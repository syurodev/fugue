use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    div, point, Context, Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, ScrollDelta, ScrollEvent,
    TestAppContext, VisualTestContext, Window,
};
use gpui_component::ThemeMode;

use super::*;
use crate::data_grid_source::{CellTone, ColumnHead, GridCell, SortOrder};

const CMD: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

/// A page of made-up rows that notes every cell it is asked for.
struct Page {
    generation: u64,
    rows: usize,
    cols: usize,
    status: GridStatus,
    asked: Rc<RefCell<Vec<(usize, usize)>>>,
}

impl Default for Page {
    fn default() -> Self {
        Self { generation: 0, rows: 50_000, cols: 100, status: GridStatus::Ready, asked: Rc::default() }
    }
}

impl GridSource for Page {
    fn generation(&self) -> u64 {
        self.generation
    }

    fn rows(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }

    fn column(&self, col: usize) -> ColumnHead<'_> {
        ColumnHead { name: "column", detail: Some("text"), sort: (col == 1).then_some(SortOrder::Descending) }
    }

    fn cell(&self, row: usize, col: usize) -> GridCell<'_> {
        self.asked.borrow_mut().push((row, col));
        match (row, col) {
            (0, 1) => GridCell::new("", CellTone::Null),
            (0, 2) => GridCell::new("a\nb", CellTone::Normal),
            _ => GridCell::new(format!("{row}:{col}"), CellTone::Normal),
        }
    }

    fn status(&self) -> GridStatus {
        self.status.clone()
    }
}

struct Host {
    grid: Entity<DataGrid<Page>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(crate::screen_px(800.0)).h(crate::screen_px(400.0)).child(self.grid.clone())
    }
}

struct Bench<'a> {
    cx: &'a mut VisualTestContext,
    grid: Entity<DataGrid<Page>>,
    page: Entity<Page>,
    events: Rc<RefCell<Vec<GridEvent>>>,
}

fn open(cx: &mut TestAppContext, page: Page) -> Bench<'_> {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::apply(ThemeMode::Dark, cx);
    });
    let events: Rc<RefCell<Vec<GridEvent>>> = Rc::default();
    let log = events.clone();
    let (host, cx) = cx.add_window_view(move |_, cx| {
        let page = cx.new(|_| page);
        let grid = cx.new(|cx| {
            DataGrid::new(page, "Made-up rows", cx)
                .retry_slot(|_, _| div().debug_selector(|| "retry".into()).child("Try again").into_any_element())
        });
        cx.subscribe(&grid, move |_, _, event: &GridEvent, _| log.borrow_mut().push(event.clone())).detach();
        Host { grid }
    });
    let grid = host.read_with(cx, |host, _| host.grid.clone());
    let page = grid.read_with(cx, |grid, _| grid.source.clone());
    let mut bench = Bench { cx, grid, page, events };
    bench.frame();
    bench
}

impl Bench<'_> {
    fn frame(&mut self) {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    fn change(&mut self, change: impl FnOnce(&mut Page)) {
        self.page.update(self.cx, |page, cx| {
            change(page);
            cx.notify();
        });
        self.frame();
    }

    fn took(&mut self) -> Vec<GridEvent> {
        std::mem::take(&mut *self.events.borrow_mut())
    }

    /// The rows and columns asked for by one more frame.
    fn asked(&mut self) -> (Vec<usize>, Vec<usize>, usize) {
        self.page.read_with(self.cx, |page, _| page.asked.borrow_mut().clear());
        self.frame();
        let asked = self.page.read_with(self.cx, |page, _| page.asked.borrow().clone());
        let (mut rows, mut cols): (Vec<usize>, Vec<usize>) = asked.iter().copied().unzip();
        rows.sort_unstable();
        rows.dedup();
        cols.sort_unstable();
        cols.dedup();
        (rows, cols, asked.len())
    }

    /// The middle of what is `(x, y)` pixels from the grid's corner.
    fn point(&mut self, x: f32, y: f32) -> Point<Pixels> {
        let origin = self.grid.read_with(self.cx, |grid, _| grid.origin);
        origin + point(crate::screen_px(x), crate::screen_px(y))
    }

    fn geometry(&mut self) -> Geometry {
        self.grid.read_with(self.cx, |grid, _| grid.geometry)
    }

    /// The left edge and width of column `col` from the grid's corner.
    fn column(&mut self, col: usize) -> (f32, f32) {
        let (g, left, width, scroll) = self.grid.read_with(self.cx, |grid, _| {
            let at = grid.model.offsets();
            (grid.geometry, at[col], at[col + 1] - at[col], grid.scroll.at().0)
        });
        (g.number_w + left - scroll, width)
    }

    fn row_y(&mut self, row: usize) -> f32 {
        let scroll = self.scroll().1;
        let g = self.geometry();
        g.header_h + row as f32 * g.row_h - scroll + g.row_h / 2.0
    }

    fn cell(&mut self, row: usize, col: usize) -> Point<Pixels> {
        let (left, _) = self.column(col);
        let y = self.row_y(row);
        self.point(left + 10.0, y)
    }

    fn click(&mut self, at: Point<Pixels>, modifiers: Modifiers) {
        self.cx.simulate_click(at, modifiers);
        self.frame();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.frame();
    }

    fn double_click(&mut self, at: Point<Pixels>) {
        for count in [1, 2] {
            let button = MouseButton::Left;
            let modifiers = Modifiers::default();
            self.cx.simulate_event(MouseDownEvent { button, position: at, modifiers, click_count: count, first_mouse: false });
            self.cx.simulate_event(MouseUpEvent { button, position: at, modifiers, click_count: count });
        }
        self.frame();
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        self.frame();
        self.cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        self.frame();
    }

    fn release(&mut self, at: Point<Pixels>) {
        self.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        self.frame();
    }

    fn wheel(&mut self, x: f32, y: f32) {
        let position = self.point(200.0, 200.0);
        let delta = ScrollDelta::Pixels(point(crate::screen_px(-x), crate::screen_px(-y)));
        self.cx.simulate_event(ScrollEvent { position, delta, ..Default::default() });
        self.frame();
    }

    fn scroll(&mut self) -> (f32, f32) {
        self.grid.read_with(self.cx, |grid, _| grid.scroll.at())
    }

    fn rect(&mut self) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
        self.grid.read_with(self.cx, |grid, _| grid.selected().map(|r| (r.rows, r.cols)))
    }
}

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

#[path = "data_grid_frame_tests.rs"]
mod frame;

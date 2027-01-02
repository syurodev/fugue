//! The data grid on a real frame: a page of made-up rows, a host of 800 by 400, and what a test does to them. The tests
//! are in the files named at the end, by subject.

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
    /// This column is one of numbers.
    numeric: Option<usize>,
    /// The rows past the tenth hold longer values.
    wide: bool,
    /// The cells of this column carry a jump arrow.
    jumps: Option<usize>,
    asked: Rc<RefCell<Vec<(usize, usize)>>>,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            generation: 0,
            rows: 50_000,
            cols: 100,
            status: GridStatus::Ready,
            numeric: None,
            wide: false,
            jumps: None,
            asked: Rc::default(),
        }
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
        let sort = (col == 1).then_some(SortOrder::Descending);
        ColumnHead { name: "column", detail: Some("text"), sort, numeric: self.numeric == Some(col) }
    }

    fn cell(&self, row: usize, col: usize) -> GridCell<'_> {
        self.asked.borrow_mut().push((row, col));
        let mut cell = match (row, col) {
            (0, 1) => GridCell::new("", CellTone::Null),
            (0, 2) => GridCell::new("a\nb", CellTone::Normal),
            (0, 3) => GridCell::new("NULL", CellTone::Normal),
            _ if self.wide && row >= 10 => GridCell::new(format!("a longer value {row}:{col}"), CellTone::Normal),
            _ => GridCell::new(format!("{row}:{col}"), CellTone::Normal),
        };
        cell.jump = self.jumps == Some(col);
        cell
    }

    fn status(&self) -> GridStatus {
        self.status.clone()
    }
}

struct Host {
    grid: Entity<DataGrid<Page>>,
    /// Another tab is on show.
    hidden: bool,
    /// Something lies over the foot of the grid and keeps its releases to itself, as a toast may.
    covered: bool,
    /// The keys that came past the grid.
    heard: Rc<RefCell<Vec<String>>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let heard = self.heard.clone();
        div()
            .w(crate::screen_px(800.0))
            .h(crate::screen_px(400.0))
            .on_key_down(move |event, _, _| heard.borrow_mut().push(event.keystroke.key.clone()))
            .when(!self.hidden, |el| el.child(self.grid.clone()))
            .when(self.covered, |el| {
                let cover = div().debug_selector(|| "cover".into()).absolute().left_0().top(crate::screen_px(300.0)).size_full();
                el.child(cover.on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation()))
            })
    }
}

struct Bench<'a> {
    cx: &'a mut VisualTestContext,
    host: Entity<Host>,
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
        Host { grid, hidden: false, covered: false, heard: Rc::default() }
    });
    let grid = host.read_with(cx, |host, _| host.grid.clone());
    let page = grid.read_with(cx, |grid, _| grid.source.clone());
    let mut bench = Bench { cx, host, grid, page, events };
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
        g.header_h + (row as f64 * f64::from(g.row_h) - scroll) as f32 + g.row_h / 2.0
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

    /// Lets the timers of a held drag run, a frame at a time.
    fn wait(&mut self, steps: usize) {
        for _ in 0..steps {
            self.cx.executor().advance_clock(Duration::from_millis(16));
            self.frame();
        }
    }

    fn dragging(&mut self) -> bool {
        self.grid.read_with(self.cx, |grid, _| grid.drag.is_some())
    }

    fn scroll(&mut self) -> (f32, f64) {
        self.grid.read_with(self.cx, |grid, _| grid.scroll.at())
    }

    fn rect(&mut self) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
        self.grid.read_with(self.cx, |grid, _| grid.selected().map(|s| (s.rect.rows, s.rect.cols)))
    }
}

#[path = "data_grid_a11y_tests.rs"]
mod a11y;
#[path = "data_grid_drag_tests.rs"]
mod drag;
#[path = "data_grid_frame_tests.rs"]
mod frame;
#[path = "data_grid_key_tests.rs"]
mod keys;
#[path = "data_grid_pointer_tests.rs"]
mod pointer;
#[path = "data_grid_select_api_tests.rs"]
mod select_api;

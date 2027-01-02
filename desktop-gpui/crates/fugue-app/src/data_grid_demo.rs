//! `FUGUE_DEMO=1 FUGUE_DEMO_GRID=<scene>` (FUG-453): one window with the data grid of `ui-kit` over 50,000 made-up
//! rows of 100 columns, and nothing else of the app. Scenes: `rows`, `more`, `loading`, `empty`, `failed`, `narrow`,
//! `long` (values of 10,000 characters and of 300 control characters), `cjk` (a different Chinese value in every cell,
//! almost as wide as a column may open), `ids` (numbers of 19 digits), `reload` and `stale` (rows on show while they are
//! loaded again, or after that failed), and `list`, the virtual list over the same rows, to compare frame times with. `FUGUE_PERF=1` prints them and how long the grid took to open, and
//! `FUGUE_DEMO_SCALE=1.5` draws at that text size.
//!
//! Purpose: the place the grid is seen and measured.
//! Owner: the app crate (FUG-453).
//! Callers: `main.rs`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{div, size, App, Bounds, Context, Entity, SharedString, Window, WindowBounds, WindowOptions};
use gpui_component::Root;
use ui_kit::{
    px, screen_px, CellTone, ColumnHead, ContextMenu, DataGrid, GridCell, GridEvent, GridRect, GridSource, GridStatus, ListRow, MenuEntry,
    MenuItem, SortOrder, Tokens, VirtualList,
};

use crate::perf::{self, Perf};
use crate::window_identity;

const ROWS: usize = 50_000;
const COLS: usize = 100;
/// The most cells the demo's copy writes.
const COPY_MAX: usize = 10_000;

/// The kinds of column, repeated across the page: name and type.
const KINDS: [(&str, &str); 10] = [
    ("id", "int8"),
    ("full_name", "text"),
    ("note", "text"),
    ("balance", "numeric(12,2)"),
    ("deleted_at", "timestamptz"),
    ("nickname", "varchar(40)"),
    ("greeting", "text"),
    ("payload", "jsonb"),
    ("active", "bool"),
    ("check_result", "text"),
];

const NAMES: [&str; 5] = ["Nguyễn Thị Ánh", "Trần Đức Hùng", "Lê Quỳnh Như", "Phạm Gia Bảo", "Đỗ Khải Hoàn"];
const NOTES: [&str; 6] = [
    "first line\nsecond line",
    "tab\there",
    "abc\u{202E}gnp.exe",
    "bell\u{7} and nul\0",
    "shipped 🚀 ok ✅",
    "a long note that goes on well past the width of its column so that the end of it is not shown at all",
];
const GREETINGS: [&str; 4] = ["مرحبا بالعالم", "שלום עולם", "Xin chào 👨‍👩‍👧", "hello"];

/// One cell of the made-up page.
fn value(row: usize, col: usize) -> (String, CellTone, bool) {
    let n = row * 7 + col;
    match col % KINDS.len() {
        0 => ((row + 1 + col * 1_000).to_string(), CellTone::Number, false),
        1 => (NAMES[n % NAMES.len()].into(), CellTone::Normal, false),
        2 => (NOTES[n % NOTES.len()].into(), CellTone::Normal, false),
        3 => (format!("{}.{:02}", (n * 131) % 100_000, n % 100), CellTone::Number, false),
        4 if row.is_multiple_of(3) => (format!("2026-12-{:02} 08:{:02}:00+07", 1 + n % 28, n % 60), CellTone::Normal, false),
        4 => (String::new(), CellTone::Null, false),
        5 if row % 4 == 1 => (String::new(), CellTone::Empty, false),
        // Texts that read like the grid's own words.
        5 if row % 4 == 2 => ((if row % 8 == 2 { "NULL" } else { "empty" }).into(), CellTone::Normal, false),
        5 => (format!("user{}", n % 997), CellTone::Normal, false),
        6 => (GREETINGS[n % GREETINGS.len()].into(), CellTone::Normal, false),
        7 => (format!("{{\"n\":{n},\"tags\":[\"a\",\"b\"]"), CellTone::Normal, true),
        8 => (if n.is_multiple_of(2) { "true" } else { "false" }.into(), CellTone::Muted, false),
        _ if row % 5 == 2 => ("could not be read".into(), CellTone::Error, false),
        _ => ("ok".into(), CellTone::Normal, false),
    }
}

/// The `cjk` scene: 28 Chinese characters that no other cell has.
fn chinese(row: usize, col: usize) -> String {
    (0..28).filter_map(|i| char::from_u32(0x4E00 + ((row * 2_801 + col * 97 + i * 13) % 6_000) as u32)).collect()
}

/// The `ids` scene: where a number stands, one of 19 digits.
fn long_ids(row: usize, col: usize) -> String {
    match value(row, col).1 {
        CellTone::Number => (9_223_372_036_854_000_000_u64 + (row * 100 + col) as u64).to_string(),
        _ => value(row, col).0,
    }
}

/// The values of the `long` scene, each far longer than a cell writes.
fn long_values() -> [String; 4] {
    ["many words in one value ".repeat(420), "\u{1}".repeat(300), "line\n".repeat(2_000), "kết quả 🚀 👨‍👩‍👧 東京 ".repeat(500)]
}

/// The page held whole, as a module holds one: all text in one buffer.
#[derive(Default)]
struct Page {
    generation: u64,
    rows: usize,
    text: String,
    ends: Vec<u32>,
    names: Vec<String>,
    sort: Option<(usize, SortOrder)>,
    status: GridStatus,
    /// Every cell takes one of these instead.
    long: Option<[String; 4]>,
}

impl Page {
    fn new(rows: usize, status: GridStatus) -> Self {
        Self::of(rows, status, |row, col| value(row, col).0)
    }

    fn of(rows: usize, status: GridStatus, text: impl Fn(usize, usize) -> String) -> Self {
        let names = (0..COLS)
            .map(|col| match col / KINDS.len() {
                0 => KINDS[col % KINDS.len()].0.to_owned(),
                n => format!("{}_{}", KINDS[col % KINDS.len()].0, n + 1),
            })
            .collect();
        let mut page = Self { rows, names, status, ..Self::default() };
        page.ends.reserve(rows * COLS);
        for row in 0..rows {
            for col in 0..COLS {
                page.text.push_str(&text(row, col));
                page.ends.push(u32::try_from(page.text.len()).unwrap_or(u32::MAX));
            }
        }
        page
    }

    fn held(&self, row: usize, col: usize) -> &str {
        let at = row * COLS + col;
        let start = at.checked_sub(1).map_or(0, |before| self.ends[before]);
        &self.text[start as usize..self.ends[at] as usize]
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
        COLS
    }

    fn column(&self, col: usize) -> ColumnHead<'_> {
        let sort = self.sort.filter(|(by, _)| *by == col).map(|(_, order)| order);
        let kind = KINDS[col % KINDS.len()].1;
        ColumnHead { name: &self.names[col], detail: Some(kind), sort, numeric: matches!(kind, "int8" | "numeric(12,2)") }
    }

    fn cell(&self, row: usize, col: usize) -> GridCell<'_> {
        if let Some(long) = &self.long {
            return GridCell::new(long[(row + col) % long.len()].as_str(), CellTone::Normal);
        }
        let (_, tone, cut) = value(row, col);
        GridCell { text: self.held(row, col).into(), tone, cut, jump: false }
    }

    fn status(&self) -> GridStatus {
        self.status.clone()
    }
}

/// Tabs and line ends inside a value are written as two characters, so that one value stays one field.
fn tsv(page: &Page, rect: &GridRect) -> String {
    let mut out = String::new();
    for row in rect.rows.clone().take(COPY_MAX / rect.cols.len().max(1)) {
        for (n, col) in rect.cols.clone().enumerate() {
            if n > 0 {
                out.push('\t');
            }
            out.push_str(&page.cell(row, col).text.replace('\t', "\\t").replace('\n', "\\n"));
        }
        out.push('\n');
    }
    out
}

enum Body {
    Grid(Entity<DataGrid<Page>>),
    List(Entity<VirtualList>),
}

struct Demo {
    body: Body,
    menu: Entity<ContextMenu>,
    /// What the grid last told, so that a screenshot shows the events.
    said: SharedString,
    narrow: bool,
    perf: Option<Rc<RefCell<Perf>>>,
}

impl Demo {
    fn grid(scene: &str, window: &mut Window, cx: &mut Context<Self>) -> Body {
        let page = cx.new(|_| match scene {
            "loading" => Page::new(0, GridStatus::Loading),
            "empty" => Page::new(0, GridStatus::Ready),
            "failed" => Page::new(0, GridStatus::Failed("The server closed the connection.".into())),
            "more" => Page::new(40, GridStatus::LoadingMore),
            "long" => Page { long: Some(long_values()), ..Page::new(ROWS, GridStatus::Ready) },
            "cjk" => Page::of(200, GridStatus::Ready, chinese),
            "ids" => Page::of(200, GridStatus::Ready, long_ids),
            "reload" => Page::new(200, GridStatus::Loading),
            "stale" => Page::new(200, GridStatus::Failed("The server closed the connection.".into())),
            _ => Page::new(ROWS, GridStatus::Ready),
        });
        let again = page.clone();
        let began = Instant::now();
        let grid = cx.new(|cx| {
            DataGrid::new(page.clone(), "Made-up rows", cx).retry_slot(move |_, _| {
                let page = again.clone();
                ui_kit::button("retry", "Try again", ui_kit::ButtonKind::Secondary, ui_kit::ControlSize::Compact)
                    .on_click(move |_, _, cx| {
                        page.update(cx, |page, cx| {
                            page.status = GridStatus::Loading;
                            cx.notify();
                        });
                    })
                    .into_any_element()
            })
        });
        if perf::enabled() {
            eprintln!("grid opened in {:.1} ms", began.elapsed().as_secs_f64() * 1e3);
        }
        cx.subscribe_in(&grid, window, move |this: &mut Self, _, event: &GridEvent, window, cx| {
            this.said = match event {
                GridEvent::Activate { row, col } => format!("Activate row {}, column {}", row + 1, col + 1),
                GridEvent::Copy(rect) => {
                    ui_kit::copy_text(tsv(page.read(cx), rect), cx);
                    format!("Copy {} x {}", rect.rows.len(), rect.cols.len())
                }
                GridEvent::Menu { row, col, at } => {
                    let items =
                        vec![MenuEntry::Item(MenuItem::new("copy", "Copy value")), MenuEntry::Item(MenuItem::new("view", "View value"))];
                    this.menu.update(cx, |menu, cx| menu.open(*at, items, |_, _, _| {}, window, cx));
                    format!("Menu row {}, column {}", row + 1, col + 1)
                }
                GridEvent::NearEnd => "Near the end".to_owned(),
                GridEvent::Sort { col } => {
                    let col = *col;
                    page.update(cx, |page, cx| {
                        let next = match page.sort {
                            Some((by, SortOrder::Ascending)) if by == col => SortOrder::Descending,
                            _ => SortOrder::Ascending,
                        };
                        page.sort = Some((col, next));
                        cx.notify();
                    });
                    format!("Sort by column {}", col + 1)
                }
                GridEvent::Selected(Some(rect)) => format!("Selected {} x {}", rect.rows.len(), rect.cols.len()),
                GridEvent::Selected(None) => "Nothing selected".to_owned(),
                GridEvent::Jump { row, col } => format!("Jump to ({row}, {col})"),
            }
            .into();
            cx.notify();
        })
        .detach();
        Body::Grid(grid)
    }

    fn list(window: &mut Window, cx: &mut Context<Self>) -> Body {
        let page = Rc::new(Page::new(ROWS, GridStatus::Ready));
        let rows = (0..ROWS).map(|row| ListRow::item(row.to_string())).collect();
        let list = cx.new(|cx| {
            VirtualList::new(
                move |row, _, _| {
                    let at: usize = row.row.key.parse().unwrap_or_default();
                    let cells = (0..8).map(|col| {
                        let (written, ..) = value(at, col);
                        let text = SharedString::from(page.held(at, col).replace(char::is_control, " "));
                        div().w(px(150.0)).truncate().child(if written.is_empty() { "NULL".into() } else { text })
                    });
                    div().flex().gap_2().children(cells).into_any_element()
                },
                window,
                cx,
            )
        });
        list.update(cx, |list, cx| list.set_rows(rows, cx));
        Body::List(list)
    }
}

impl Render for Demo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let body = match &self.body {
            Body::Grid(grid) => grid.clone().into_any_element(),
            Body::List(list) => list.clone().into_any_element(),
        };
        let slot = ui_kit::island(cx).flex_1().min_h_0().when(self.narrow, |el| el.w(px(360.0))).child(body);
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .bg(t.app_bg)
            .text_color(t.fg)
            .child(div().flex_1().min_h_0().flex().flex_col().child(slot))
            .child(div().flex_shrink_0().text_size(px(12.0)).text_color(t.fg_muted).child(self.said.clone()))
            .child(self.menu.clone())
            .children(self.perf.as_ref().map(perf::probe))
    }
}

/// Opens the one window of the demo.
pub(crate) fn open(scene: String, launched: Instant, cx: &mut App) {
    // The text size of the interface (FUG-572), which this window has no preferences to read from.
    if let Some(scale) = std::env::var("FUGUE_DEMO_SCALE").ok().and_then(|v| v.parse().ok()) {
        ui_kit::set_scale(scale, cx);
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(screen_px(1200.0), screen_px(760.0)), cx))),
        inactive_frame_interval: Some(ui_kit::FRAME_BEHIND),
        ..WindowOptions::default()
    };
    let opened = window_identity::open(cx, options, move |window, cx| {
        let view = cx.new(|cx| {
            let body = if scene == "list" { Demo::list(window, cx) } else { Demo::grid(&scene, window, cx) };
            Demo {
                body,
                menu: cx.new(ContextMenu::new),
                said: "Made-up rows".into(),
                narrow: scene == "narrow",
                perf: Perf::from_env(launched, 0),
            }
        });
        cx.new(|cx| Root::new(view, window, cx))
    });
    opened.detach_and_log_err(cx);
}

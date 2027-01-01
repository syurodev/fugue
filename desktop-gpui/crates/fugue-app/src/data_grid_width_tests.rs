//! A column of the data grid is as wide as what is drawn in it (FUG-453), with the bundled font and the platform's own
//! text system: the one of the other tests gives every character the same width, knows no font features and lacks no
//! character.

use std::borrow::Cow;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{font, App, Entity, FontFeatures, TestAppContext, TestDispatcher, TextRun, WindowTextSystem};
use gpui_component::{ActiveTheme as _, ThemeMode};
use ui_kit::{px, CellTone, ColumnHead, DataGrid, GridCell, GridSource};

/// The largest number of a signed 64-bit column.
const LONG: &str = "9223372036854775807";
/// The widest a column is made by measuring, and by fitting it.
const COL_AUTO: f32 = 360.0;
const COL_MAX: f32 = 640.0;
/// The room a cell keeps at both sides of its text, and its border.
const AROUND: f32 = 2.0 * 8.0 + 1.0;

/// Chinese text, longer further down: the longest is neither the first nor shaped by chance.
fn chinese(row: usize) -> String {
    "漢字寬度測試".chars().cycle().take(5 + row % 17 + usize::from(row == 30) * 5).collect()
}

struct Page {
    words: Vec<String>,
}

impl GridSource for Page {
    fn rows(&self) -> usize {
        self.words.len()
    }

    fn columns(&self) -> usize {
        2
    }

    fn column(&self, col: usize) -> ColumnHead<'_> {
        ColumnHead { name: "n", detail: None, sort: None, numeric: col == 0 }
    }

    fn cell(&self, row: usize, col: usize) -> GridCell<'_> {
        match col {
            0 => GridCell::new(LONG, CellTone::Number),
            _ => GridCell::new(Cow::Borrowed(self.words[row].as_str()), CellTone::Normal),
        }
    }
}

/// The width of `text` as a cell draws it.
fn drawn(text: &str, features: FontFeatures, cx: &App) -> f32 {
    let mut face = font(cx.theme().font_family.clone());
    face.features = features;
    let run =
        TextRun { len: text.len(), font: face, color: cx.theme().foreground, background_color: None, underline: None, strikethrough: None };
    let shaper = WindowTextSystem::new(cx.text_system().clone());
    shaper.shape_line(text.to_owned().into(), px(12.0), &[run], None).width.as_f32()
}

/// A grid of `words` over the real text system.
fn grid_of(words: Vec<String>) -> (TestAppContext, Entity<DataGrid<Page>>) {
    let platform = gpui_platform::current_platform(true);
    let mut cx = TestAppContext::build_with_text_system(TestDispatcher::new(0), None, platform.text_system());
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::load_fonts(cx);
        ui_kit::apply(ThemeMode::Light, cx);
    });
    let page = cx.new(|_| Page { words });
    let grid = cx.new(|cx| DataGrid::new(page, "Made-up", cx));
    (cx, grid)
}

/// The column widths of a grid of `words`, and then what `check` says of them.
fn measured(words: Vec<String>, check: impl FnOnce(f32, f32, &App)) {
    let (mut cx, grid) = grid_of(words);
    let widths = grid.read_with(&cx, |grid, _| (ui_kit::column_width(grid, 0), ui_kit::column_width(grid, 1)));
    let (Some(number), Some(text)) = widths else { panic!("two columns") };
    cx.update(|cx| check(number, text, cx));
    cx.quit();
}

#[test]
fn a_long_number_and_chinese_text_fit_the_columns_measured_for_them() {
    let words: Vec<String> = (0..50).map(chinese).collect();
    let longest = chinese(30);
    measured(words, |number, text, cx| {
        let tabular = FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]));
        let (long, plain) = (drawn(LONG, tabular, cx), drawn(LONG, FontFeatures::default(), cx));
        assert!(long > plain, "tabular digits are the wider ones: {long} {plain}");
        assert!(number - AROUND >= long, "{number} holds {long}");
        let widest = drawn(&longest, FontFeatures::default(), cx);
        // Without a Chinese font on the machine narrower boxes are drawn, and the column may keep an em for each.
        let most = widest.max(longest.chars().count() as f32 * px(12.0).as_f32());
        assert!(text - AROUND >= widest && text - AROUND < most + 12.0, "{text} for {widest}");
    });
}

/// Right to left text, whose characters are narrow, beside a joined emoji, which is wide: one must not be measured by
/// what the others taught.
#[test]
fn every_one_of_a_few_repeated_greetings_fits_its_column() {
    const GREETINGS: [&str; 4] = ["مرحبا بالعالم", "שלום עולם", "Xin chào 👨\u{200D}👩\u{200D}👧", "hello"];
    let words: Vec<String> = GREETINGS.iter().cycle().take(50).map(|word| (*word).to_owned()).collect();
    measured(words, |_, text, cx| {
        let drawn = GREETINGS.map(|word| drawn(word, FontFeatures::default(), cx));
        let widest = drawn.into_iter().fold(0.0, f32::max);
        assert!(text - AROUND >= widest && text - AROUND < widest + 12.0, "{text} for {drawn:?}");
    });
}

/// A long run of joined emoji is mostly characters that add no width: it is read to its end all the same. Without an
/// emoji font the parts are drawn one by one, wider still.
#[test]
fn a_long_run_of_joined_emoji_is_measured_whole() {
    let families = "👨\u{200D}👩\u{200D}👧".repeat(40);
    let (mut cx, grid) = grid_of(vec![families.clone(); 5]);
    let width = |cx: &TestAppContext| grid.read_with(cx, |grid, _| ui_kit::column_width(grid, 1)).unwrap();
    let drawn = cx.update(|cx| drawn(&families, FontFeatures::default(), cx));
    assert!(width(&cx) >= (drawn + AROUND).min(COL_AUTO), "{} for {drawn}", width(&cx));
    grid.update(&mut cx, |grid, cx| grid.fit(1, cx));
    assert!(width(&cx) >= (drawn + AROUND).min(COL_MAX), "{} for {drawn}", width(&cx));
    cx.quit();
}

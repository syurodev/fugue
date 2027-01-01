//! A column of the data grid is as wide as what is drawn in it (FUG-453), with the bundled font and the platform's own
//! text system: the one of the other tests gives every character the same width, knows no font features and lacks no
//! character.

use std::borrow::Cow;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{font, px, App, FontFeatures, TestAppContext, TestDispatcher, TextRun, WindowTextSystem};
use gpui_component::{ActiveTheme as _, ThemeMode};
use ui_kit::{CellTone, ColumnHead, DataGrid, GridCell, GridSource};

/// The largest number of a signed 64-bit column.
const LONG: &str = "9223372036854775807";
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

#[test]
fn a_long_number_and_chinese_text_fit_the_columns_measured_for_them() {
    let platform = gpui_platform::current_platform(true);
    let mut cx = TestAppContext::build_with_text_system(TestDispatcher::new(0), None, platform.text_system());
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::load_fonts(cx);
        ui_kit::apply(ThemeMode::Light, cx);
    });
    let words: Vec<String> = (0..50).map(chinese).collect();
    let longest = chinese(30);
    let page = cx.new(|_| Page { words });
    let grid = cx.new(|cx| DataGrid::new(page, "Made-up", cx));
    let widths = grid.read_with(&cx, |grid, _| (ui_kit::column_width(grid, 0), ui_kit::column_width(grid, 1)));
    let (Some(number), Some(text)) = widths else { panic!("two columns") };
    cx.update(|cx| {
        let tabular = FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]));
        let (long, plain) = (drawn(LONG, tabular, cx), drawn(LONG, FontFeatures::default(), cx));
        assert!(long > plain, "tabular digits are the wider ones: {long} {plain}");
        assert!(number - AROUND >= long, "{number} holds {long}");
        let widest = drawn(&longest, FontFeatures::default(), cx);
        assert!(text - AROUND >= widest && text - AROUND < widest + 12.0, "{text} for {widest}");
    });
    cx.quit();
}

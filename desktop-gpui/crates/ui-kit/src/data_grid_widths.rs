//! How wide a column is to be read: its header and some of its values, measured by the font's advances.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{font, App, FontId, TextSystem};

use crate::data_grid_layout::SORT_W;
use crate::data_grid_source::{CellTone, GridSource};
use crate::data_grid_text::shown;
use crate::theme::{TEXT_CAPTION, TEXT_SM};

/// The room at each side of a cell's text, in design pixels.
pub(crate) const CELL_PAD: f32 = 8.0;
/// The mark of a cut cell or of an error, with its gap.
pub(crate) const MARK_W: f32 = 16.0;
/// A little over the sum of the advances, so that a value that fits is not cut by rounding.
const SLACK: f32 = 3.0;

/// Widths in design pixels, each character measured once.
pub(crate) struct Measure {
    text: Arc<TextSystem>,
    font: FontId,
    advances: HashMap<char, f32>,
}

impl Measure {
    pub fn new(cx: &App) -> Self {
        let text = cx.text_system().clone();
        let font = text.resolve_font(&font("Inter"));
        Self { text, font, advances: HashMap::new() }
    }

    /// The width of `s` at `size`. Digits all take the width of a zero, as the grid's tabular figures do.
    fn of(&mut self, s: &str, size: f32) -> f32 {
        let (text, font) = (&self.text, self.font);
        let em: f32 = s
            .chars()
            .map(|c| if c.is_ascii_digit() { '0' } else { c })
            .map(|c| {
                *self.advances.entry(c).or_insert_with(|| match c {
                    // Combining marks stand on the letter before.
                    '\u{0300}'..='\u{036F}' => 0.0,
                    // One that the font does not have is drawn by another: about as wide as it is high.
                    c => text.advance(font, gpui::px(1.0), c).map_or(1.2, |a| a.width.as_f32()),
                })
            })
            .sum();
        em * size
    }

    /// What column `col` needs for its header and its values in `rows`.
    pub fn column<S: GridSource + ?Sized>(&mut self, source: &S, col: usize, rows: impl Iterator<Item = usize>) -> f32 {
        let head = source.column(col);
        let detail = head.detail.map_or(0.0, |detail| self.of(detail, TEXT_CAPTION));
        let mut widest = self.of(head.name, TEXT_SM).max(detail) + SORT_W - CELL_PAD;
        for row in rows {
            let cell = source.cell(row, col);
            let (written, cut) = shown(&cell.text, cell.tone);
            let marks = f32::from(u8::from(cut || cell.cut)) + f32::from(u8::from(cell.tone == CellTone::Error));
            widest = widest.max(self.of(&written, TEXT_SM) + marks * MARK_W);
        }
        widest + 2.0 * CELL_PAD + SLACK
    }
}

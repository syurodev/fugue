//! How wide a column is to be read: its header and some of its values, as they are drawn. A character the font has is
//! counted by its advance; a text with one it lacks (an emoji, Chinese) is shaped, fallback fonts and joiners and all.
//! A value is read no further than the widest a column can be.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{font, transparent_black, App, Font, FontId, FontWeight, SharedString, TextRun, TextSystem, WindowTextSystem};
use gpui_component::ActiveTheme as _;

use crate::data_grid_layout::SORT_W;
use crate::data_grid_source::{CellTone, GridSource};
use crate::data_grid_text::{shown, word};
use crate::rows::tabular_figures;
use crate::theme::{TEXT_CAPTION, TEXT_SM};

/// The room at each side of a cell's text, in design pixels.
pub(crate) const CELL_PAD: f32 = 8.0;
/// The mark of a cut cell or of an error, with its gap.
pub(crate) const MARK_W: f32 = 16.0;
/// The room at each side of the word in the pill of NULL and empty, and the pill's borders.
pub(crate) const PILL_PAD: f32 = 5.0;
const PILL_BORDERS: f32 = 2.0;
/// A little over the sum of the advances, so that a value that fits is not cut by rounding.
const SLACK: f32 = 3.0;
/// The least a character the font lacks is taken to be, in ems: how much of a text is worth shaping.
const LACKED_LEAST: f32 = 0.5;

struct Face {
    font: Font,
    id: FontId,
    advances: HashMap<char, Option<f32>>,
}

/// Widths in design pixels, each character measured once.
pub(crate) struct Measure {
    text: Arc<TextSystem>,
    shaper: WindowTextSystem,
    /// The cells' face, and the names' in the header.
    regular: Face,
    medium: Face,
}

impl Measure {
    pub fn new(cx: &App) -> Self {
        let text = cx.text_system().clone();
        let face = |weight, features| {
            let mut font = font(cx.theme().font_family.clone());
            (font.weight, font.features) = (weight, features);
            let id = text.resolve_font(&font);
            Face { font, id, advances: HashMap::new() }
        };
        let regular = face(FontWeight::NORMAL, tabular_figures());
        let medium = face(FontWeight::MEDIUM, Default::default());
        Self { shaper: WindowTextSystem::new(text.clone()), text, regular, medium }
    }

    /// The width of `s` at `size`, or some width past `cap` once it is known to be wider. Digits all take the width of
    /// a zero, as the grid's tabular figures do.
    fn of(&mut self, s: &str, size: f32, medium: bool, cap: f32) -> f32 {
        let face = if medium { &mut self.medium } else { &mut self.regular };
        let (text, id) = (&self.text, face.id);
        let (mut em, mut lacked) = (0.0_f32, false);
        let mut end = s.len();
        for (at, c) in s.char_indices() {
            let c = if c.is_ascii_digit() && !medium { '0' } else { c };
            let advance = *face.advances.entry(c).or_insert_with(|| text.advance(id, gpui::px(1.0), c).ok().map(|a| a.width.as_f32()));
            lacked |= advance.is_none();
            em += advance.unwrap_or(LACKED_LEAST);
            if em * size > cap {
                end = at + c.len_utf8();
                break;
            }
        }
        if !lacked {
            return em * size;
        }
        let line = SharedString::from(s[..end].to_owned());
        let run = TextRun {
            len: line.len(),
            font: face.font.clone(),
            color: transparent_black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        self.shaper.shape_line(line, gpui::px(size), &[run], None).width.as_f32()
    }

    /// What column `col` needs for its header and its values in `rows`, as far as `cap`.
    pub fn column<S: GridSource + ?Sized>(&mut self, source: &S, col: usize, rows: impl Iterator<Item = usize>, cap: f32) -> f32 {
        let head = source.column(col);
        let name = shown(head.name, CellTone::Normal).0;
        let detail = head.detail.map_or(0.0, |detail| self.of(&shown(detail, CellTone::Normal).0, TEXT_CAPTION, false, cap));
        let mut widest = self.of(&name, TEXT_SM, true, cap).max(detail) + SORT_W - CELL_PAD;
        for row in rows {
            if widest > cap {
                break;
            }
            let cell = source.cell(row, col);
            let (written, cut) = shown(&cell.text, cell.tone);
            let marks = f32::from(u8::from(cut || cell.cut)) + f32::from(u8::from(cell.tone == CellTone::Error));
            let width = if cell.text.is_empty() && word(cell.tone).is_some() {
                self.of(&written, TEXT_CAPTION, false, cap) + 2.0 * PILL_PAD + PILL_BORDERS
            } else {
                self.of(&written, TEXT_SM, false, cap)
            };
            widest = widest.max(width + marks * MARK_W);
        }
        widest + 2.0 * CELL_PAD + SLACK
    }
}

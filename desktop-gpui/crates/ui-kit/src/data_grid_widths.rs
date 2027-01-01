//! How wide a column is to be read: its header and some of its values, as they are drawn. A character the font has is
//! counted by its advance; a text with one it lacks (an emoji, Chinese) is shaped, fallback fonts and joiners and all,
//! but only the few of a column that promise to be the widest: shaping is the slow part. A value is read no further
//! than the widest a column can be.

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
/// What one is guessed to be, in ems, before any was shaped: a Chinese character's width.
const LACKED_GUESS: f32 = 1.0;
/// The most values of one column that are shaped to learn how wide it is, while `SHAPED_BUDGET` lasts; after it one.
/// A shaped line of Chinese takes about 0.1 ms: a hundred columns must not add up to a visible wait.
const SHAPED_MAX: usize = 3;
/// How many values one measure shapes three to a column: the columns measured first are the ones in view.
const SHAPED_BUDGET: usize = 60;

/// How a text is drawn.
#[derive(Clone, Copy)]
enum Style {
    /// A cell's text.
    Plain,
    /// A number's, whose digits all take one width.
    Tabular,
    /// A header's name.
    Name,
}

/// A value with characters the font lacks, until it is shaped.
struct Guess {
    text: String,
    style: Style,
    /// The guessed width of the text, and the room its marks take beside it.
    width: f32,
    marks: f32,
}

/// The widest of `widest` and of what is `guessed`: the `most` that promise to be the widest are shaped, and the rest
/// are taken to fall short of their guesses as much as those did at most. Nothing more is shaped past `cap`.
fn settle(mut widest: f32, mut guessed: Vec<Guess>, cap: f32, most: usize, mut shape: impl FnMut(&Guess) -> f32) -> f32 {
    guessed.sort_by(|a, b| (b.width + b.marks).total_cmp(&(a.width + a.marks)));
    let mut ratio = 0.0_f32;
    for (n, guess) in guessed.iter().enumerate() {
        if widest > cap {
            break;
        }
        if n == most {
            return widest.max(guess.width * ratio + guess.marks);
        }
        let width = shape(guess);
        ratio = ratio.max(width / guess.width.max(f32::EPSILON));
        widest = widest.max(width + guess.marks);
    }
    widest
}

/// The two scripts with thousands of characters: Chinese ideographs and Korean syllables.
fn block(c: char) -> Option<usize> {
    match c {
        '\u{3400}'..='\u{9FFF}' => Some(0),
        '\u{AC00}'..='\u{D7AF}' => Some(1),
        _ => None,
    }
}

struct Face {
    font: Font,
    id: FontId,
    advances: HashMap<char, Option<f32>>,
    /// A script of `block` the font was seen to lack: its other characters are not looked up, one by one they are slow.
    lacks: [bool; 2],
}

/// Widths in design pixels, each character measured once.
pub(crate) struct Measure {
    text: Arc<TextSystem>,
    shaper: WindowTextSystem,
    /// The faces of `Style`, in its order.
    faces: [Face; 3],
    /// The width of a tabular digit in ems: the font's advance table does not know of font features, so it is shaped.
    digit: f32,
    /// The values shaped so far.
    shaped: usize,
}

impl Measure {
    pub fn new(cx: &App) -> Self {
        let text = cx.text_system().clone();
        let face = |weight, features| {
            let mut font = font(cx.theme().font_family.clone());
            (font.weight, font.features) = (weight, features);
            let id = text.resolve_font(&font);
            Face { font, id, advances: HashMap::new(), lacks: [false; 2] }
        };
        let faces = [
            face(FontWeight::NORMAL, Default::default()),
            face(FontWeight::NORMAL, tabular_figures()),
            face(FontWeight::MEDIUM, Default::default()),
        ];
        let mut measure = Self { shaper: WindowTextSystem::new(text.clone()), text, faces, digit: 0.0, shaped: 0 };
        measure.digit = measure.shape("0", 100.0, Style::Tabular) / 100.0;
        measure
    }

    fn shape(&self, s: &str, size: f32, style: Style) -> f32 {
        let line = SharedString::from(s.to_owned());
        let run = TextRun {
            len: line.len(),
            font: self.faces[style as usize].font.clone(),
            color: transparent_black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        self.shaper.shape_line(line, gpui::px(size), &[run], None).width.as_f32()
    }

    /// The width of `s` at `size` by its characters' advances, or some width past `cap` once it is known to be wider.
    /// With it, how much of `s` is to be shaped when the font lacks some of them and the width is a guess.
    fn read(&mut self, s: &str, size: f32, style: Style, cap: f32) -> (f32, Option<usize>) {
        let face = &mut self.faces[style as usize];
        let (text, id) = (&self.text, face.id);
        let (mut em, mut lacked) = (0.0_f32, 0_u16);
        let mut end = s.len();
        for (at, c) in s.char_indices() {
            if matches!(style, Style::Tabular) && c.is_ascii_digit() {
                em += self.digit;
            } else {
                let script = block(c);
                let advance = if script.is_some_and(|script| face.lacks[script]) {
                    None
                } else {
                    let found =
                        *face.advances.entry(c).or_insert_with(|| text.advance(id, gpui::px(1.0), c).ok().map(|a| a.width.as_f32()));
                    if let (Some(script), None) = (script, found) {
                        face.lacks[script] = true;
                    }
                    found
                };
                lacked += u16::from(advance.is_none());
                em += advance.unwrap_or(0.0);
            }
            if (em + f32::from(lacked) * LACKED_LEAST) * size > cap {
                end = at + c.len_utf8();
                break;
            }
        }
        ((em + f32::from(lacked) * LACKED_GUESS) * size, (lacked > 0).then_some(end))
    }

    /// What column `col` needs for its header and its values in `rows`, as far as `cap`.
    pub fn column<S: GridSource + ?Sized>(&mut self, source: &S, col: usize, rows: impl Iterator<Item = usize>, cap: f32) -> f32 {
        let head = source.column(col);
        let mut header = |text: &str, size, style| {
            let text = shown(text, CellTone::Normal).0;
            match self.read(&text, size, style, cap) {
                (_, Some(end)) => self.shape(&text[..end], size, style),
                (width, None) => width,
            }
        };
        let detail = head.detail.map_or(0.0, |detail| header(detail, TEXT_CAPTION, Style::Plain));
        let mut widest = header(head.name, TEXT_SM, Style::Name).max(detail) + SORT_W - CELL_PAD;
        let mut guessed = Vec::new();
        for row in rows {
            if widest > cap {
                break;
            }
            let cell = source.cell(row, col);
            let (written, cut) = shown(&cell.text, cell.tone);
            let mut marks = f32::from(u8::from(cut || cell.cut)) + f32::from(u8::from(cell.tone == CellTone::Error));
            marks *= MARK_W;
            let pill = cell.text.is_empty() && word(cell.tone).is_some();
            let (size, style) = if pill {
                marks += 2.0 * PILL_PAD + PILL_BORDERS;
                (TEXT_CAPTION, Style::Plain)
            } else if head.numeric || cell.tone == CellTone::Number {
                (TEXT_SM, Style::Tabular)
            } else {
                (TEXT_SM, Style::Plain)
            };
            match self.read(&written, size, style, cap) {
                (width, Some(end)) => guessed.push(Guess { text: written[..end].to_owned(), style, width, marks }),
                (width, None) => widest = widest.max(width + marks),
            }
        }
        // A pill has no character the font lacks, so every guess is of the cells' size.
        let most = if self.shaped < SHAPED_BUDGET { SHAPED_MAX } else { 1 };
        let mut shaped = 0;
        let widest = settle(widest, guessed, cap, most, |guess| {
            shaped += 1;
            self.shape(&guess.text, TEXT_SM, guess.style)
        });
        self.shaped += shaped;
        widest + 2.0 * CELL_PAD + SLACK
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guess(width: f32) -> Guess {
        Guess { text: String::new(), style: Style::Plain, width, marks: 1.0 }
    }

    #[test]
    fn only_the_widest_guesses_are_shaped_and_the_rest_follow_them() {
        let mut shaped = Vec::new();
        let guesses = [10.0, 50.0, 30.0, 40.0, 20.0].map(guess).into_iter().collect();
        // Each is half as wide again as guessed, but the widest one.
        let widest = settle(5.0, guesses, 1_000.0, 3, |g| {
            shaped.push(g.width);
            if g.width == 50.0 {
                25.0
            } else {
                g.width * 1.5
            }
        });
        assert_eq!(shaped, [50.0, 40.0, 30.0]);
        assert_eq!(widest, 61.0, "the widest shaped one, with its mark");
        // The one after the last shaped is taken to grow as the others did at most.
        let guesses = [100.0, 99.0, 98.0, 97.0].map(guess).into_iter().collect();
        let widest = settle(5.0, guesses, 1_000.0, 3, |g| if g.width == 98.0 { 196.0 } else { g.width });
        assert_eq!(widest, 197.0);
        let guesses = [100.0, 99.0, 98.0, 97.0].map(guess).into_iter().collect();
        let widest = settle(5.0, guesses, 1_000.0, 3, |g| g.width * 2.0);
        assert_eq!(widest, 201.0);
    }

    #[test]
    fn nothing_is_shaped_once_the_column_is_past_its_cap() {
        let mut shaped = 0;
        let count = |_: &Guess| {
            shaped += 1;
            500.0
        };
        assert_eq!(settle(5.0, [50.0, 40.0].map(guess).into_iter().collect(), 360.0, 3, count), 501.0);
        assert_eq!(shaped, 1);
        assert_eq!(settle(400.0, vec![guess(50.0)], 360.0, 3, |_| unreachable!("past the cap already")), 400.0);
    }
}

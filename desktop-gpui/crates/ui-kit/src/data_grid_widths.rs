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
/// The most values of one column that are shaped to learn how wide it is, while `SHAPED_BUDGET` lasts; after it one.
/// A shaped line of Chinese takes about 0.1 ms: a hundred columns must not add up to a visible wait.
const SHAPED_MAX: usize = 3;
/// How many values one measure shapes three to a column: the columns measured first are the ones in view.
const SHAPED_BUDGET: usize = 60;

/// How a text is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Style {
    /// A cell's text.
    Plain,
    /// A number's, whose digits all take one width.
    Tabular,
    /// A header's name.
    Name,
}

/// A value with characters the font lacks, until it is shaped: its width in parts, in pixels.
struct Guess {
    text: String,
    style: Style,
    /// What the font's advances tell of.
    known: f32,
    /// The emoji, Chinese, Japanese and Korean characters it lacks, which are about as wide as `lacked` says.
    wide: f32,
    /// The other characters it lacks at one em each, which most of them fall well short of.
    other: f32,
    /// The room its marks take beside the text.
    marks: f32,
}

impl Guess {
    /// With `other` characters found to be `ratio` of an em.
    fn estimate(&self, ratio: f32) -> f32 {
        self.known + self.wide + self.other * ratio + self.marks
    }
}

/// The widest of `widest` and of what is `guessed`. Equal values count once. The few that promise to be the widest are
/// shaped (`spent` counts them over the columns of one measure), and the rest are estimated: a wide character at its
/// own width, whatever was shaped, and the others by how far the shaped values of only such fell short of an em.
/// Nothing more is shaped past `cap`.
fn settle(mut widest: f32, mut guessed: Vec<Guess>, cap: f32, spent: &mut usize, mut shape: impl FnMut(&Guess) -> f32) -> f32 {
    let most = if *spent < SHAPED_BUDGET { SHAPED_MAX } else { 1 };
    guessed.sort_by(|a, b| b.estimate(1.0).total_cmp(&a.estimate(1.0)).then_with(|| a.text.cmp(&b.text)));
    guessed.dedup_by(|a, b| a.text == b.text && a.style == b.style && a.marks == b.marks);
    let mut ratio = None::<f32>;
    let mut shaped = 0;
    for guess in guessed.iter().take(most) {
        if widest > cap {
            return widest;
        }
        let width = shape(guess);
        shaped += 1;
        *spent += 1;
        if guess.wide == 0.0 && guess.other > 0.0 {
            ratio = Some(ratio.unwrap_or(0.0).max((width - guess.known) / guess.other));
        }
        widest = widest.max(width + guess.marks);
    }
    guessed.iter().skip(shaped).fold(widest, |widest, guess| widest.max(guess.estimate(ratio.unwrap_or(1.0))))
}

/// How wide a character the font lacks is taken to be.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lacked {
    /// Nothing of its own: what joins or varies the one before.
    Nothing,
    /// This many ems, or a little less.
    Wide(f32),
    /// Anything up to about an em.
    Other,
}

/// `joined` is that a zero width joiner came before: an emoji after one is part of the emoji it joins.
fn lacked(c: char, joined: bool) -> Lacked {
    match c {
        '\u{200D}' | '\u{FE0E}' | '\u{FE0F}' | '\u{20E3}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}' => Lacked::Nothing,
        // Two of these are one flag.
        '\u{1F1E6}'..='\u{1F1FF}' => Lacked::Wide(0.65),
        '\u{2300}'..='\u{23FF}' | '\u{2600}'..='\u{27BF}' | '\u{2B00}'..='\u{2BFF}' | '\u{1F000}'..='\u{1FAFF}' => {
            if joined {
                Lacked::Nothing
            } else {
                Lacked::Wide(1.3)
            }
        }
        '\u{1100}'..='\u{11FF}' | '\u{2E80}'..='\u{A4CF}' | '\u{AC00}'..='\u{D7AF}' | '\u{F900}'..='\u{FAFF}' => Lacked::Wide(1.0),
        '\u{FE30}'..='\u{FE4F}' | '\u{FF00}'..='\u{FF60}' | '\u{FFE0}'..='\u{FFE6}' | '\u{20000}'..='\u{3FFFD}' => Lacked::Wide(1.0),
        _ => Lacked::Other,
    }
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

    /// The width of `s` at `size` in the parts of a `Guess`, read until it is sure to be past `cap`. With it, when the
    /// font lacks some of its characters, how much of `s` is to be shaped.
    fn read(&mut self, s: &str, size: f32, style: Style, cap: f32) -> (Guess, Option<usize>) {
        let face = &mut self.faces[style as usize];
        let (text, id) = (&self.text, face.id);
        let (mut known, mut wide, mut other) = (0.0_f32, 0.0_f32, 0.0_f32);
        // The characters the font lacks, and those of them that add a width.
        let (mut missing, mut sized) = (0_u16, 0_u16);
        let (mut end, mut joined) = (s.len(), false);
        for (at, c) in s.char_indices() {
            let after_joiner = std::mem::replace(&mut joined, c == '\u{200D}');
            if matches!(style, Style::Tabular) && c.is_ascii_digit() {
                known += self.digit;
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
                match advance {
                    Some(advance) => known += advance,
                    None => {
                        missing += 1;
                        let kind = lacked(c, after_joiner);
                        sized += u16::from(kind != Lacked::Nothing);
                        match kind {
                            Lacked::Nothing => {}
                            Lacked::Wide(em) => wide += em,
                            Lacked::Other => other += 1.0,
                        }
                    }
                }
            }
            if (known + f32::from(sized) * LACKED_LEAST) * size > cap {
                end = at + c.len_utf8();
                break;
            }
        }
        let guess = Guess { text: String::new(), style, known: known * size, wide: wide * size, other: other * size, marks: 0.0 };
        (guess, (missing > 0).then_some(end))
    }

    /// What column `col` needs for its header and its values in `rows`, as far as `cap`.
    pub fn column<S: GridSource + ?Sized>(&mut self, source: &S, col: usize, rows: impl Iterator<Item = usize>, cap: f32) -> f32 {
        let head = source.column(col);
        let mut header = |text: &str, size, style| {
            let text = shown(text, CellTone::Normal).0;
            match self.read(&text, size, style, cap) {
                (_, Some(end)) => self.shape(&text[..end], size, style),
                (read, None) => read.estimate(1.0),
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
            let mut marks =
                f32::from(u8::from(cut || cell.cut)) + f32::from(u8::from(cell.tone == CellTone::Error)) + f32::from(u8::from(cell.jump));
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
                (read, Some(end)) => guessed.push(Guess { text: written[..end].to_owned(), marks, ..read }),
                (read, None) => widest = widest.max(read.estimate(1.0) + marks),
            }
        }
        // A pill has no character the font lacks, so every guess is of the cells' size.
        let mut spent = self.shaped;
        let widest = settle(widest, guessed, cap, &mut spent, |guess| self.shape(&guess.text, TEXT_SM, guess.style));
        self.shaped = spent;
        widest + 2.0 * CELL_PAD + SLACK
    }
}

#[cfg(test)]
#[path = "data_grid_widths_tests.rs"]
mod tests;

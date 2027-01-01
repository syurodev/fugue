//! How a cell's untrusted text is written (FUG-453): one line, nothing unseen, nothing that turns the row round. Pure.

use std::borrow::Cow;

use crate::data_grid_source::CellTone;
use crate::dialog_rules::{hidden, reorders};

/// The most characters one cell takes from its value, and the most it writes. The rest is marked as cut.
pub(crate) const SHOWN_MAX: usize = 300;
/// The most tag characters that build one flag: a region of up to five and the one that ends it.
const TAGS_MAX: u8 = 6;

/// Stands for a space that is not the ordinary one.
const OPEN_BOX: &str = "\u{2423}";

/// What a cell writes, and whether the text was cut here. The work is bounded by `SHOWN_MAX`, whatever the length.
pub(crate) fn shown(text: &str, tone: CellTone) -> (Cow<'_, str>, bool) {
    if text.is_empty() {
        return (Cow::Borrowed(word(tone).unwrap_or_default()), false);
    }
    let (end, mut cut) = match text.char_indices().nth(SHOWN_MAX) {
        Some((end, _)) => (end, true),
        None => (text.len(), false),
    };
    let text = &text[..end];
    let mut run = Run::default();
    if text.chars().all(|c| run.take(c) == Written::Itself) {
        return (Cow::Borrowed(text), cut);
    }
    let mut out = String::with_capacity(text.len() + 16);
    let (mut run, mut room, mut prev) = (Run::default(), SHOWN_MAX, None);
    for c in text.chars() {
        let mut one = [0; 4];
        let code;
        let written = match run.take(c) {
            // A Windows line end is one break.
            _ if c == '\n' && prev == Some('\r') => "",
            Written::Itself => c.encode_utf8(&mut one),
            Written::Break => "\u{21B5}",
            Written::Tab => "\u{2192}",
            Written::Space => OPEN_BOX,
            Written::Code => {
                code = format!("<U+{:04X}>", u32::from(c));
                &code
            }
        };
        let width = written.chars().count();
        if width > room {
            cut = true;
            break;
        }
        out.push_str(written);
        room -= width;
        prev = Some(c);
    }
    (Cow::Owned(out), cut)
}

/// The word the grid writes in the place of a value that is not there or has nothing in it.
pub(crate) fn word(tone: CellTone) -> Option<&'static str> {
    match tone {
        CellTone::Null => Some("NULL"),
        CellTone::Empty => Some("empty"),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Written {
    Itself,
    Break,
    Tab,
    /// A space with a width of its own.
    Space,
    /// Its code point, as `<U+XXXX>`.
    Code,
}

/// What stood before a character, as far as it matters. The joiners, selectors and tags that build an emoji or join
/// letters of other scripts are written as they are only where they build something: anywhere else they hide text.
#[derive(Clone, Copy, Default)]
struct Run {
    prev: Prev,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Prev {
    /// The start, or a character that is written as a code or a mark.
    #[default]
    Nothing,
    /// A visible character: plain ASCII or not.
    Ascii(char),
    Other,
    /// The black flag, which tags turn into the flag of a region.
    Flag,
    Selector {
        /// The emoji selector, after which a joiner may stand.
        emoji: bool,
    },
    Joiner,
    Tag(u8),
}

impl Run {
    fn take(&mut self, c: char) -> Written {
        let (written, next) = self.judge(c);
        self.prev = next;
        written
    }

    fn judge(&self, c: char) -> (Written, Prev) {
        let other = matches!(self.prev, Prev::Other | Prev::Flag);
        match c {
            ' ' => (Written::Itself, Prev::Ascii(c)),
            '\r' | '\n' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}' => (Written::Break, Prev::Nothing),
            '\t' => (Written::Tab, Prev::Nothing),
            '\u{00A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{205F}' => (Written::Space, Prev::Nothing),
            // The spaces of French and of Japanese text, which are ordinary there.
            '\u{202F}' | '\u{3000}' => (Written::Itself, Prev::Nothing),
            '\u{200C}' | '\u{200D}' if other || self.prev == (Prev::Selector { emoji: true }) => (Written::Itself, Prev::Joiner),
            '\u{FE00}'..='\u{FE0F}' => {
                // A digit with the emoji selector is a key cap.
                let key_cap = c == '\u{FE0F}' && matches!(self.prev, Prev::Ascii('0'..='9' | '#' | '*'));
                if other || key_cap {
                    (Written::Itself, Prev::Selector { emoji: c == '\u{FE0F}' })
                } else {
                    (Written::Code, Prev::Nothing)
                }
            }
            '\u{E0020}'..='\u{E007F}' => {
                let had = match self.prev {
                    Prev::Flag => Some(0),
                    Prev::Tag(n) => Some(n),
                    _ => None,
                };
                // The one that ends a region ends the run: nothing hidden follows it.
                match had.filter(|n| *n < TAGS_MAX) {
                    Some(n) => (Written::Itself, Prev::Tag(if c == '\u{E007F}' { TAGS_MAX } else { n + 1 })),
                    None => (Written::Code, Prev::Nothing),
                }
            }
            '\u{1F3F4}' => (Written::Itself, Prev::Flag),
            c if reorders(c) || hidden(c) => (Written::Code, Prev::Nothing),
            c if c.is_ascii() => (Written::Itself, Prev::Ascii(c)),
            _ => (Written::Itself, Prev::Other),
        }
    }
}

/// What a screen reader says for a cell. `is_word`: what is written is the grid's word, not the value.
pub(crate) fn spoken(written: &str, tone: CellTone, is_word: bool, cut: bool) -> String {
    let mut out = match tone {
        CellTone::Error => format!("error: {written}"),
        CellTone::Null if is_word => "null value".to_owned(),
        CellTone::Empty if is_word => "empty value".to_owned(),
        _ => written.to_owned(),
    };
    if cut {
        out.push_str(", cut");
    }
    out
}

#[cfg(test)]
#[path = "data_grid_text_tests.rs"]
mod tests;

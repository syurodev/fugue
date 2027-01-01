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
    let mut chars = text.chars().peekable();
    if std::iter::from_fn(|| chars.next().map(|c| run.take(c, chars.peek().copied()))).all(|written| written == Written::Itself) {
        return (Cow::Borrowed(text), cut);
    }
    let mut out = String::with_capacity(text.len() + 16);
    let (mut run, mut room, mut prev) = (Run::default(), SHOWN_MAX, None);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let mut one = [0; 4];
        let code;
        let written = match run.take(c, chars.peek().copied()) {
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

/// What stood before a character, as far as it matters. The joiners, selectors and tags that build an emoji, join
/// letters of other scripts or pick a character's form are written as they are only where they do that: anywhere else
/// they hide text.
#[derive(Clone, Copy, Default)]
struct Run {
    prev: Prev,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Prev {
    /// The start, or a character that is written as a code or a mark.
    #[default]
    Nothing,
    /// A visible character of plain ASCII, or the space.
    Ascii(char),
    /// A visible character that is not ASCII and none of the others here.
    Other,
    /// A letter or mark of a script that joiners shape.
    Joins,
    Emoji,
    /// A Chinese character, which an ideographic selector gives one of its forms.
    Han,
    /// A Mongolian letter, which its own selectors give one of its forms.
    Mongolian,
    /// The black flag, which tags turn into the flag of a region.
    Flag,
    Selector {
        /// The emoji selector after an emoji, which may still be joined to another.
        emoji: bool,
    },
    Joiner,
    Tag(u8),
}

/// What a joiner or non-joiner may follow: the letters and marks of the scripts whose letters they join or hold apart
/// (Arabic and its relatives, Syriac, N'Ko, the Indic scripts, Tibetan, Myanmar, Khmer, Mongolian and their like). After
/// any other, Latin, Greek or Han alike, one only hides.
fn takes_joiners(c: char) -> bool {
    matches!(
        c,
        '\u{0600}'..='\u{109F}'
            | '\u{1700}'..='\u{1C4F}'
            | '\u{1CD0}'..='\u{1CFF}'
            | '\u{A800}'..='\u{AAFF}'
            | '\u{ABC0}'..='\u{ABFF}'
            | '\u{FB50}'..='\u{FDFF}'
            | '\u{FE70}'..='\u{FEFC}'
            | '\u{10A00}'..='\u{11FFF}'
            | '\u{1E900}'..='\u{1E95F}'
    )
}

/// What emoji are made of. The two arrows end the ones that shake or nod their head.
fn emoji(c: char) -> bool {
    matches!(
        c,
        '\u{2194}' | '\u{2195}' | '\u{2300}'..='\u{23FF}' | '\u{2600}'..='\u{27BF}' | '\u{2B00}'..='\u{2BFF}' | '\u{1F000}'..='\u{1FAFF}'
    )
}

impl Run {
    /// How `c` is written, `next` being the character after it.
    fn take(&mut self, c: char, next: Option<char>) -> Written {
        let (written, prev) = self.judge(c, next);
        self.prev = prev;
        written
    }

    fn judge(&self, c: char, next: Option<char>) -> (Written, Prev) {
        let joins = matches!(self.prev, Prev::Joins | Prev::Mongolian);
        let after_emoji = matches!(self.prev, Prev::Emoji | Prev::Flag);
        let other = joins || after_emoji || matches!(self.prev, Prev::Other | Prev::Han);
        // One that picks a form: written where `after` stood just before, and then no more.
        let form = |after: bool| match after {
            true => (Written::Itself, Prev::Selector { emoji: false }),
            false => (Written::Code, Prev::Nothing),
        };
        match c {
            ' ' => (Written::Itself, Prev::Ascii(c)),
            '\r' | '\n' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}' => (Written::Break, Prev::Nothing),
            '\t' => (Written::Tab, Prev::Nothing),
            '\u{00A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{205F}' => (Written::Space, Prev::Nothing),
            // The spaces of French and of Japanese text, which are ordinary there.
            '\u{202F}' | '\u{3000}' => (Written::Itself, Prev::Nothing),
            '\u{200C}' | '\u{200D}' if joins => (Written::Itself, Prev::Joiner),
            // Between two emoji it makes them one; with nothing to join it only hides.
            '\u{200D}' if (after_emoji || self.prev == (Prev::Selector { emoji: true })) && next.is_some_and(emoji) => {
                (Written::Itself, Prev::Joiner)
            }
            // An ASCII word taking the ending of another script: the non-joiner stands between the two.
            '\u{200C}'
                if matches!(self.prev, Prev::Ascii(p) if p != ' ') && next.is_some_and(|c| takes_joiners(c) && c.is_alphabetic()) =>
            {
                (Written::Itself, Prev::Joiner)
            }
            '\u{FE00}'..='\u{FE0F}' => {
                // A digit with the emoji selector is a key cap.
                let key_cap = c == '\u{FE0F}' && matches!(self.prev, Prev::Ascii('0'..='9' | '#' | '*'));
                if other || key_cap {
                    (Written::Itself, Prev::Selector { emoji: c == '\u{FE0F}' && after_emoji })
                } else {
                    (Written::Code, Prev::Nothing)
                }
            }
            '\u{E0100}'..='\u{E01EF}' => form(self.prev == Prev::Han),
            '\u{180B}'..='\u{180D}' | '\u{180F}' => form(self.prev == Prev::Mongolian),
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
            '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}' => {
                (Written::Itself, Prev::Han)
            }
            '\u{1820}'..='\u{1878}' | '\u{1880}'..='\u{18AA}' => (Written::Itself, Prev::Mongolian),
            c if takes_joiners(c) => (Written::Itself, Prev::Joins),
            c if emoji(c) => (Written::Itself, Prev::Emoji),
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

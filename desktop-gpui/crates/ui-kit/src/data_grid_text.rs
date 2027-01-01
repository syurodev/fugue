//! How a cell's untrusted text is written (FUG-453): one line, nothing unseen, nothing that turns the row round. Pure.

use std::borrow::Cow;

use crate::data_grid_source::CellTone;
use crate::dialog_rules::{hidden, reorders};

/// The most characters one cell writes. The rest is marked as cut.
pub(crate) const SHOWN_MAX: usize = 300;

/// What a cell writes, and whether the text was cut here. The work is bounded by `SHOWN_MAX`, whatever the length.
pub(crate) fn shown(text: &str, tone: CellTone) -> (Cow<'_, str>, bool) {
    if text.is_empty() {
        let word = match tone {
            CellTone::Null => "NULL",
            CellTone::Empty => "empty",
            _ => "",
        };
        return (Cow::Borrowed(word), false);
    }
    let (end, cut) = match text.char_indices().nth(SHOWN_MAX) {
        Some((end, _)) => (end, true),
        None => (text.len(), false),
    };
    let text = &text[..end];
    let mut prev = None;
    let plain = text.chars().all(|c| {
        let plain = !unseen(prev, c);
        prev = Some(c);
        plain
    });
    if plain {
        return (Cow::Borrowed(text), cut);
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut prev = None;
    for c in text.chars() {
        match c {
            // A Windows line end is one break.
            '\n' if prev == Some('\r') => {}
            '\r' | '\n' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}' => out.push('\u{21B5}'),
            '\t' => out.push('\u{2192}'),
            c if unseen(prev, c) => out.push_str(&format!("<U+{:04X}>", u32::from(c))),
            c => out.push(c),
        }
        prev = Some(c);
    }
    (Cow::Owned(out), cut)
}

/// Whether a character would not be seen as itself. The joiners and variation selectors that build an emoji or join
/// letters of other scripts are left alone, except after plain ASCII, where they only hide.
fn unseen(prev: Option<char>, c: char) -> bool {
    if c == ' ' {
        return false;
    }
    let joins = matches!(c, '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0020}'..='\u{E007F}');
    if joins {
        // A digit with a selector is an emoji key cap.
        let key_cap = c == '\u{FE0F}' && prev.is_some_and(|p| p.is_ascii_digit() || matches!(p, '#' | '*'));
        return !key_cap && prev.is_none_or(|p| p.is_ascii());
    }
    reorders(c) || hidden(c)
}

/// What a screen reader says for a cell.
pub(crate) fn spoken(written: &str, tone: CellTone, cut: bool) -> String {
    let mut out = match tone {
        CellTone::Error => format!("error: {written}"),
        CellTone::Empty if written == "empty" => "empty text".to_owned(),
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

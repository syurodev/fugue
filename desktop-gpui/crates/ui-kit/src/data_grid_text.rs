//! What a cell writes (FUG-453): its text as `one_line` draws it, or the grid's word for no value. Pure.

use std::borrow::Cow;

use crate::data_grid_source::CellTone;
use crate::one_line::one_line;

/// The most characters one cell takes from its value, and the most it writes. The rest is marked as cut.
pub(crate) const SHOWN_MAX: usize = 300;

/// What a cell writes, and whether the text was cut here.
pub(crate) fn shown(text: &str, tone: CellTone) -> (Cow<'_, str>, bool) {
    if text.is_empty() {
        return (Cow::Borrowed(word(tone).unwrap_or_default()), false);
    }
    one_line(text, SHOWN_MAX)
}

/// The word the grid writes in the place of a value that is not there or has nothing in it.
pub(crate) fn word(tone: CellTone) -> Option<&'static str> {
    match tone {
        CellTone::Null => Some("NULL"),
        CellTone::Empty => Some("empty"),
        _ => None,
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

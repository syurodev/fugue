//! Display form of untrusted text: invisible characters become visible `\u{HEX}` escapes, a long
//! run of blanks becomes a count, and what is cut is reported. It never strips.

use std::fmt::Write;

use crate::unicode::{is_extended_pictographic, is_rtl, needs_escape, VS16, ZWJ};

/// This many line breaks in one run of blanks push what follows out of sight.
const BLANK_LINES: usize = 8;
/// And this many blanks on one line.
const BLANK_COLUMNS: usize = 80;

/// Escaped text and what was found in it, also past the cut.
#[derive(Default)]
pub(crate) struct Escaped {
    pub(crate) text: String,
    pub(crate) hidden: bool,
    pub(crate) rtl: bool,
    pub(crate) truncated: bool,
}

impl Escaped {
    fn push(&mut self, piece: &str, max: usize) {
        if self.truncated {
            return;
        }
        if self.text.len() + piece.len() > max {
            self.truncated = true;
        } else {
            self.text.push_str(piece);
        }
    }
}

/// Whether the previous character may take a joiner.
#[derive(Default, Clone, Copy)]
pub(crate) struct Joining {
    base: bool,
    base_or_selector: bool,
}

impl Joining {
    /// Whether `c` is one of the two joiners an emoji sequence may hold here; takes it when so.
    pub(crate) fn allows(&mut self, c: char, next: Option<char>) -> bool {
        let allowed = (c == VS16 && self.base) || (c == ZWJ && self.base_or_selector && next.is_some_and(is_extended_pictographic));
        if allowed {
            *self = Self { base: false, base_or_selector: c == VS16 };
        }
        allowed
    }

    /// Notes a character that was not a joiner; `shown` when it went out as itself.
    pub(crate) fn follow(&mut self, c: char, shown: bool) {
        let emoji = shown && is_extended_pictographic(c);
        *self = Self { base: emoji, base_or_selector: emoji };
    }
}

fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n')
}

/// The blanks of one line, or their count when there are too many to see past.
fn blanks(line: &str) -> String {
    if line.len() < BLANK_COLUMNS {
        return line.to_string();
    }
    let code = if line.bytes().all(|b| b == b'\t') { "9" } else { "20" };
    format!("\\u{{{code}*{}}}", line.len())
}

/// A run of blanks written so that what follows it stays in sight, or `None` to leave it.
fn collapsed(run: &str) -> Option<String> {
    let lines = run.matches('\n').count();
    if lines >= BLANK_LINES {
        let tail = run.rsplit('\n').next().unwrap_or_default();
        return Some(format!("\n\\u{{A*{lines}}}\n{}", blanks(tail)));
    }
    run.split('\n').any(|line| line.len() >= BLANK_COLUMNS).then(|| run.split('\n').map(blanks).collect::<Vec<_>>().join("\n"))
}

/// Escapes `text`, cut at `max` bytes on a character boundary and never inside an escape. With
/// `rtl`, strong right-to-left characters are escaped too, so that a command stays in logical
/// order on every client; those set `rtl`, not `hidden`.
pub(crate) fn escape(text: &str, max: usize, rtl: bool) -> Escaped {
    let mut out = Escaped::default();
    out.text.reserve(text.len().min(max));
    let mut joining = Joining::default();
    let mut rest = text;
    let mut after_blank = false;
    let mut scratch = String::new();
    while let Some(c) = rest.chars().next() {
        // Past the cut only the flags matter, and they can no longer change.
        if out.truncated && out.hidden && (out.rtl || !rtl) {
            break;
        }
        if is_blank(c) && !after_blank {
            let length = rest.find(|c| !is_blank(c)).unwrap_or(rest.len());
            if let Some(shown) = collapsed(&rest[..length]) {
                out.hidden = true;
                out.push(&shown, max);
                joining = Joining::default();
                rest = &rest[length..];
                continue;
            }
        }
        after_blank = is_blank(c);
        let (piece, after) = rest.split_at(c.len_utf8());
        rest = after;
        if joining.allows(c, after.chars().next()) {
            out.push(piece, max);
            continue;
        }
        let (hidden, reordering) = (needs_escape(c), rtl && !needs_escape(c) && is_rtl(c));
        out.hidden |= hidden;
        out.rtl |= reordering;
        joining.follow(c, !hidden && !reordering);
        if hidden || reordering {
            scratch.clear();
            // Writing into a `String` cannot fail.
            let _ = write!(scratch, "\\u{{{:X}}}", u32::from(c));
            out.push(&scratch, max);
        } else {
            out.push(piece, max);
        }
    }
    out
}

/// [`escape`] for text that has no truncation flag on the card: a cut one ends in an ellipsis.
pub(crate) fn escape_marked(text: &str, max: usize, rtl: bool) -> Escaped {
    let escaped = escape(text, max, rtl);
    if !escaped.truncated {
        return escaped;
    }
    let mut shorter = escape(text, max.saturating_sub('…'.len_utf8()), rtl);
    shorter.text.push('…');
    shorter
}

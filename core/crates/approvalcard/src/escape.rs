//! Display form of untrusted text: invisible characters become visible `\u{HEX}` escapes, a long
//! run of blanks becomes a count, and what is cut is reported. It never strips.

use std::fmt::Write;

use crate::padding::is_padded;
use crate::unicode::{is_extended_pictographic, is_mark, is_rtl, needs_escape, VS16, ZWJ};

/// This many line breaks in one run of blanks push what follows out of sight.
const BLANK_LINES: usize = 8;
/// And this many blanks on one line.
const BLANK_COLUMNS: usize = 80;
/// More marks than this on one character are no writing.
pub(crate) const MARKS_PER_CHARACTER: usize = 4;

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

/// The blanks of one line, or their counts, run by run, when there are too many to see past.
fn blanks(line: &str) -> String {
    if line.len() < BLANK_COLUMNS {
        return line.to_string();
    }
    let mut out = String::new();
    let mut rest = line;
    while let Some(first) = rest.chars().next() {
        let after = rest.trim_start_matches(first);
        let code = if first == '\t' { "9" } else { "20" };
        // Writing into a `String` cannot fail.
        let _ = write!(out, "\\u{{{code}*{}}}", rest.len() - after.len());
        rest = after;
    }
    out
}

/// How many spaces and tabs the lines that are collapsed away held.
fn dropped(lines: &str) -> String {
    let counts = [("20", lines.matches(' ').count()), ("9", lines.matches('\t').count())];
    counts.iter().filter(|(_, count)| *count > 0).map(|(code, count)| format!("\\u{{{code}*{count}}}")).collect()
}

/// A run of blanks written so that what follows it stays in sight, or `None` to leave it.
fn collapsed(run: &str) -> Option<String> {
    let lines = run.matches('\n').count();
    if lines >= BLANK_LINES {
        let (before, tail) = run.rsplit_once('\n').unwrap_or_default();
        return Some(format!("\n\\u{{A*{lines}}}{}\n{}", dropped(before), blanks(tail)));
    }
    run.split('\n').any(|line| line.len() >= BLANK_COLUMNS).then(|| run.split('\n').map(blanks).collect::<Vec<_>>().join("\n"))
}

/// How one text is escaped.
#[derive(Clone, Copy, Default)]
struct Mode {
    /// Strong right-to-left characters are escaped too, so that a command stays in logical order
    /// on every client; those set `rtl`, not `hidden`.
    rtl: bool,
    /// The text is content, not escaped yet: a `\u{` it holds is told apart from an escape.
    content: bool,
    /// Nothing is read past the cut; the caller learns what is there from another pass.
    stop_at_cut: bool,
}

/// Escapes `text`, cut at `max` bytes on a character boundary and never inside an escape.
pub(crate) fn escape(text: &str, max: usize, rtl: bool) -> Escaped {
    escape_as(text, max, Mode { rtl, content: true, stop_at_cut: false })
}

/// The start of a text whose flags another pass finds: it stops where the text is cut.
pub(crate) fn escape_start(text: &str, max: usize) -> Escaped {
    let mut out = escape_as(text, max, Mode { rtl: true, content: true, stop_at_cut: true });
    out.hidden |= is_padded(text) || text.split(|c| !is_blank(c)).any(|run| collapsed(run).is_some());
    out
}

/// For text that already holds escapes of this module: theirs are left as they are.
pub(crate) fn escape_again(text: &str, max: usize, rtl: bool) -> Escaped {
    escape_as(text, max, Mode { rtl, content: false, stop_at_cut: false })
}

fn escape_as(text: &str, max: usize, mode: Mode) -> Escaped {
    let mut out = Escaped::default();
    out.text.reserve(text.len().min(max));
    out.hidden = mode.content && !mode.stop_at_cut && is_padded(text);
    let mut joining = Joining::default();
    let mut rest = text;
    let mut after_blank = false;
    let mut marks = 0_usize;
    let mut scratch = String::new();
    while let Some(c) = rest.chars().next() {
        // Past the cut only the flags matter, and they can no longer change.
        if out.truncated && (mode.stop_at_cut || (out.hidden && (out.rtl || !mode.rtl))) {
            break;
        }
        if is_blank(c) && !after_blank {
            let length = rest.find(|c| !is_blank(c)).unwrap_or(rest.len());
            if let Some(shown) = collapsed(&rest[..length]) {
                out.hidden = true;
                out.push(&shown, max);
                joining = Joining::default();
                marks = 0;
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
        marks = if is_mark(c) { marks + 1 } else { 0 };
        if mode.content && c == '\\' && after.starts_with("u{") {
            out.push("\\u{5C}", max);
            joining.follow(c, true);
            continue;
        }
        // A tower of marks covers the lines around it.
        let hidden = needs_escape(c) || marks > MARKS_PER_CHARACTER;
        let reordering = mode.rtl && !hidden && is_rtl(c);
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
    marked(text, max, |text, max| escape(text, max, rtl))
}

/// [`escape_again`] with the ellipsis of [`escape_marked`].
pub(crate) fn mark_again(text: &str, max: usize) -> Escaped {
    marked(text, max, |text, max| escape_again(text, max, false))
}

fn marked(text: &str, max: usize, escape: impl Fn(&str, usize) -> Escaped) -> Escaped {
    let escaped = escape(text, max);
    if !escaped.truncated {
        return escaped;
    }
    let mut shorter = escape(text, max.saturating_sub('…'.len_utf8()));
    shorter.text.push('…');
    shorter
}

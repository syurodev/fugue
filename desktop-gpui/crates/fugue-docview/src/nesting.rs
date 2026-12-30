//! A bound on how deep a text may nest before the Markdown view reads it (FUG-496). The view converts and lays out what
//! is nested by calling itself, so a few hundred `>`, `- ` or `*` in a row overflow the stack and end the app, and the
//! text comes from a model or a file. What is nested deeper than anything a person writes is shown as it is written.

use std::borrow::Cow;

use crate::fences::{opens, shuts};

/// Quotes and lists inside one another.
const BLOCKS: usize = 16;
/// Emphasis inside emphasis, and tags inside tags.
const INLINE: usize = 32;
/// The most spaces a list line is indented by: room for `BLOCKS` levels.
const INDENT: usize = 4 * BLOCKS;

/// The length of the quote or list marker `rest` starts with, its following space included.
fn marker(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let space = |at: usize| bytes.get(at).is_none_or(|b| matches!(b, b' ' | b'\t'));
    match bytes.first()? {
        b'>' => Some(1),
        b'-' | b'*' | b'+' if space(1) => Some(1),
        b'0'..=b'9' => {
            let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            (digits <= 9 && matches!(bytes.get(digits), Some(b'.' | b')')) && space(digits + 1)).then_some(digits + 1)
        }
        _ => None,
    }
}

/// `line` with no more than `BLOCKS` containers opened by it: the marker after the last is escaped, so that it and all
/// that follows are words.
fn blocks(line: &str) -> Cow<'_, str> {
    let mut rest = line.trim_start_matches([' ', '\t']);
    let indent = line.len() - rest.len();
    let mut depth = 0;
    while let Some(length) = marker(rest) {
        if depth == BLOCKS {
            // A number is escaped at its dot, a sign before itself.
            let at = line.len() - rest.len() + if rest.starts_with(|c: char| c.is_ascii_digit()) { length - 1 } else { 0 };
            let (before, after) = line.split_at(at);
            return Cow::Owned(format!("{}\\{after}", cut_indent(before, indent)));
        }
        depth += 1;
        rest = rest[length..].trim_start_matches([' ', '\t']);
    }
    match depth {
        0 => Cow::Borrowed(line),
        _ => match cut_indent(line, indent) {
            cut if cut.len() == line.len() => Cow::Borrowed(line),
            cut => Cow::Owned(cut.into_owned()),
        },
    }
}

/// Lists also nest by indentation alone, line under line.
fn cut_indent(line: &str, indent: usize) -> Cow<'_, str> {
    match indent > INDENT {
        true => Cow::Owned(format!("{}{}", " ".repeat(INDENT), line.get(indent..).unwrap_or_default())),
        false => Cow::Borrowed(line),
    }
}

/// Counts what is open in one paragraph and escapes what would open one level too many.
#[derive(Default)]
struct Open {
    marks: usize,
    tags: usize,
}

impl Open {
    fn line(&mut self, line: &str, out: &mut String) -> bool {
        let chars: Vec<char> = line.chars().collect();
        let (mut at, mut code, mut changed) = (0, 0, false);
        while at < chars.len() {
            let c = chars[at];
            let run = chars[at..].iter().take_while(|next| **next == c).count();
            let next = |skip: usize| chars.get(at + skip).copied();
            match c {
                '\\' => {
                    out.extend(&chars[at..(at + 2).min(chars.len())]);
                    at += 2;
                    continue;
                }
                '`' => {
                    code = if code == 0 {
                        run
                    } else if code == run {
                        0
                    } else {
                        code
                    }
                }
                '*' | '_' | '~' if code == 0 => {
                    let before = at.checked_sub(1).map(|i| chars[i]);
                    let opens = next(run).is_some_and(|c| !c.is_whitespace());
                    let closes = before.is_some_and(|c| !c.is_whitespace());
                    // `_` inside a word does neither.
                    let inert = c == '_' && before.is_some_and(char::is_alphanumeric) && next(run).is_some_and(char::is_alphanumeric);
                    if !inert && closes && (self.marks > 0 || !opens) {
                        self.marks = self.marks.saturating_sub(run.min(3));
                    } else if !inert && opens {
                        if self.marks + run.min(3) > INLINE {
                            (0..run).for_each(|_| out.extend(['\\', c]));
                            (at, changed) = (at + run, true);
                            continue;
                        }
                        self.marks += run.min(3);
                    }
                }
                '<' if code == 0 => match next(1) {
                    Some('/') => self.tags = self.tags.saturating_sub(1),
                    Some(c) if c.is_ascii_alphabetic() => {
                        if self.tags == INLINE {
                            out.push_str("&lt;");
                            (at, changed) = (at + 1, true);
                            continue;
                        }
                        self.tags += 1;
                    }
                    _ => {}
                },
                _ => {}
            }
            out.extend(&chars[at..at + run]);
            at += run;
        }
        changed
    }
}

/// `source`, or a copy of it that nests no deeper than the view can draw.
pub fn tame(source: &str) -> Cow<'_, str> {
    let mut out = String::with_capacity(source.len());
    let (mut fence, mut open, mut changed) = (None, Open::default(), false);
    for line in source.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        let end = &line[bare.len()..];
        if let Some(mark) = fence {
            fence = (!shuts(bare, mark)).then_some(mark);
            out.push_str(line);
            continue;
        }
        fence = opens(bare);
        let held = blocks(bare);
        changed |= matches!(held, Cow::Owned(_));
        // A blank line, an item or a table row starts its emphasis afresh.
        if bare.trim().is_empty() || marker(bare.trim_start()).is_some() || bare.trim_start().starts_with('|') {
            open.marks = 0;
        }
        if bare.trim().is_empty() {
            open.tags = 0;
        }
        changed |= open.line(&held, &mut out);
        out.push_str(end);
    }
    match changed {
        true => Cow::Owned(out),
        false => Cow::Borrowed(source),
    }
}

#[cfg(test)]
#[path = "nesting_tests.rs"]
mod tests;

//! The syntax colours of a tool's card (FUG-718): a command as bash, a read file by its name, a diff's code by the
//! file's name, each side of a hunk apart. A card is coloured when it is first drawn open and the result is kept, so a
//! later draw parses nothing. The bounds and the time budgets are those of a code block (`ui_kit::code_highlights`).

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use fugue_store::{DiffFile, DiffLineKind};
use gpui::{App, HighlightStyle};
use gpui_component::highlighter::HighlightTheme;
use gpui_component::ActiveTheme as _;
use ui_kit::{code_highlights, grammar_of_file};

/// Coloured ranges of one text, in order, none over another.
pub(crate) type Spans = Vec<(Range<usize>, HighlightStyle)>;

/// The sides of hunks one card has parsed; the lines past them stay plain.
const MAX_SIDES: usize = 64;
/// How many cards' colours are remembered.
const KEPT: usize = 64;

/// The colours of one card: of each of its pieces that was parsed, and of the whole once all were.
struct Card {
    key: String,
    stamp: u64,
    parts: Vec<Option<Spans>>,
    done: Option<Rc<Vec<Spans>>>,
}

/// Colours by card and by what was coloured.
#[derive(Default)]
struct Kept {
    theme: Option<Arc<HighlightTheme>>,
    entries: VecDeque<Card>,
}

impl Kept {
    /// `make` asks for the colours of the card's pieces, in the same order at every call. A piece `paint` has none for
    /// yet is plain in this draw and asked again at the next; the pieces it has are kept.
    fn get(
        &mut self,
        key: &str,
        stamp: u64,
        theme: &Arc<HighlightTheme>,
        mut paint: impl FnMut(&str, &str) -> Option<Spans>,
        make: impl FnOnce(&mut dyn FnMut(&str, &str) -> Spans) -> Vec<Spans>,
    ) -> Rc<Vec<Spans>> {
        if !self.theme.as_ref().is_some_and(|held| Arc::ptr_eq(held, theme)) {
            self.theme = Some(theme.clone());
            self.entries.clear();
        }
        let at = self.entries.iter().position(|card| card.key == key && card.stamp == stamp);
        if let Some(done) = at.and_then(|at| self.entries.get(at)).and_then(|card| card.done.clone()) {
            return done;
        }
        let mut parts = at.and_then(|at| self.entries.remove(at)).map_or_else(Vec::new, |card| card.parts);
        let (mut next, mut whole) = (0, true);
        let spans = Rc::new(make(&mut |grammar, code| {
            let at = next;
            next += 1;
            if let Some(Some(spans)) = parts.get(at) {
                return spans.clone();
            }
            let painted = paint(grammar, code);
            whole &= painted.is_some();
            parts.resize(parts.len().max(next), None);
            if let Some(slot) = parts.get_mut(at) {
                slot.clone_from(&painted);
            }
            painted.unwrap_or_default()
        }));
        self.entries.retain(|card| card.key != key);
        self.entries.truncate(KEPT - 1);
        let done = whole.then(|| spans.clone());
        if whole {
            parts = Vec::new();
        }
        self.entries.push_front(Card { key: key.to_owned(), stamp, parts, done });
        spans
    }
}

thread_local! {
    static CARDS: RefCell<Kept> = RefCell::default();
}

fn kept(key: &str, stamp: u64, cx: &App, make: impl FnOnce(&mut dyn FnMut(&str, &str) -> Spans) -> Vec<Spans>) -> Rc<Vec<Spans>> {
    let theme = cx.theme().highlight_theme.clone();
    let paint = |grammar: &str, code: &str| code_highlights(grammar, code, cx);
    CARDS.with(|cards| cards.borrow_mut().get(key, stamp, &theme, paint, make))
}

fn stamp(parts: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

/// The colours of a command shown after `prefix` bytes of prompt.
pub(crate) fn command(item_id: &str, command: &str, prefix: usize, cx: &App) -> Spans {
    let spans = kept(&format!("command:{item_id}"), stamp((command, prefix)), cx, |paint| {
        let spans = paint("bash", command);
        vec![spans.into_iter().map(|(range, style)| (range.start + prefix..range.end + prefix, style)).collect()]
    });
    spans.first().cloned().unwrap_or_default()
}

/// The colours of the output of a read of the file at `path`; none for a file no grammar knows.
pub(crate) fn file(item_id: &str, path: &str, text: &str, cx: &App) -> Spans {
    let Some(grammar) = grammar_of_file(path) else { return Spans::new() };
    let spans = kept(&format!("file:{item_id}"), stamp((path, text)), cx, |paint| vec![file_spans(text, |code| paint(grammar, code))]);
    spans.first().cloned().unwrap_or_default()
}

/// The colours of every line of a diff, in the order of its files, hunks and lines.
pub(crate) fn diff(item_id: &str, files: &[DiffFile], cx: &App) -> Rc<Vec<Spans>> {
    let mut hasher = DefaultHasher::new();
    for file in files {
        file.path.hash(&mut hasher);
        for hunk in &file.hunks {
            for line in &hunk.lines {
                (side(line.kind), &line.text).hash(&mut hasher);
            }
        }
    }
    kept(&format!("diff:{item_id}"), hasher.finish(), cx, |paint| diff_spans(files, paint))
}

/// The bytes before the code in a line of a numbered listing (`  12\tcode` or with an arrow), when it is one.
fn numbered(line: &str) -> Option<usize> {
    let rest = line.trim_start_matches(' ');
    let after = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    if after.len() == rest.len() {
        return None;
    }
    let code = after.strip_prefix('\t').or_else(|| after.strip_prefix('\u{2192}'))?;
    Some(line.len() - code.len())
}

/// Colours the code of `text`: a numbered listing without its numbers, which the grammar would read as code.
fn file_spans(text: &str, paint: impl FnOnce(&str) -> Spans) -> Spans {
    if text.lines().next().and_then(numbered).is_none() {
        return paint(text);
    }
    let (mut code, mut lines, mut at) = (String::new(), Vec::new(), 0);
    for line in text.split_inclusive('\n') {
        // A line with no number is a note of the reader, not the file.
        if let Some(prefix) = numbered(line) {
            let body = line.get(prefix..).unwrap_or_default();
            lines.push((code.len()..code.len() + body.len(), at + prefix));
            code.push_str(body);
        }
        at += line.len();
    }
    let spans = paint(&code);
    let mut out = Spans::new();
    for (line, start) in lines {
        out.extend(within(&spans, line).map(|(range, style)| (range.start + start..range.end + start, style)));
    }
    out
}

/// The parts of `spans` inside `line`, counted from its start.
fn within(spans: &Spans, line: Range<usize>) -> impl Iterator<Item = (Range<usize>, HighlightStyle)> + '_ {
    let first = spans.partition_point(|(range, _)| range.end <= line.start);
    let inside = spans.iter().skip(first).take_while(move |(range, _)| range.start < line.end);
    inside.filter_map(move |(range, style)| {
        let range = range.start.max(line.start) - line.start..range.end.min(line.end) - line.start;
        (!range.is_empty()).then_some((range, *style))
    })
}

/// Which side a line is on: the old one, the new one or both (context).
fn side(kind: DiffLineKind) -> u8 {
    match kind {
        DiffLineKind::Del => 0,
        DiffLineKind::Add => 1,
        DiffLineKind::Context | DiffLineKind::Unspecified => 2,
    }
}

/// Each hunk's old and new text is parsed apart. A removed line takes its colours from the old one, an added or a
/// kept line from the new one.
fn diff_spans(files: &[DiffFile], mut paint: impl FnMut(&str, &str) -> Spans) -> Vec<Spans> {
    let total = files.iter().flat_map(|file| &file.hunks).map(|hunk| hunk.lines.len()).sum();
    let mut out = vec![Spans::new(); total];
    let (mut row, mut parsed) = (0, 0);
    for file in files {
        let grammar = grammar_of_file(&file.path);
        for hunk in &file.hunks {
            let base = row;
            row += hunk.lines.len();
            let Some(grammar) = grammar else { continue };
            // (the kind left out of the side, the kinds that take their colours from it)
            for (left_out, takes) in [(1, [0, 0]), (0, [1, 2])] {
                let wanted = hunk.lines.iter().any(|line| takes.contains(&side(line.kind)));
                if !wanted || parsed >= MAX_SIDES {
                    continue;
                }
                parsed += 1;
                let (mut code, mut lines) = (String::new(), Vec::new());
                for (ix, line) in hunk.lines.iter().enumerate().filter(|(_, line)| side(line.kind) != left_out) {
                    if takes.contains(&side(line.kind)) {
                        lines.push((base + ix, code.len()..code.len() + line.text.len()));
                    }
                    code.push_str(&line.text);
                    code.push('\n');
                }
                let spans = paint(grammar, &code);
                for (ix, line) in lines {
                    if let Some(slot) = out.get_mut(ix) {
                        *slot = within(&spans, line).collect();
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "trow_colours_tests.rs"]
mod tests;

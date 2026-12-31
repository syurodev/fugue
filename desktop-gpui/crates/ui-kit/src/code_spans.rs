//! The colours of a whole file, made beside the UI thread and held as runs in order, so that a draw looks up only the
//! runs of the lines in view. The highlight query runs here and not in the Kit, whose `styles` cannot be stopped:
//! tree-sitter asks the deadline as it goes, and stops the query past it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::{ControlFlow, Range};
use std::rc::Rc;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use gpui::{HighlightStyle, SharedString};
use gpui_base::input::{HighlightStyleResolver, SyntaxContext};
use gpui_component::highlighter::{HighlightTheme, LanguageRegistry, SyntaxHighlighter};
use tree_sitter::{Query, QueryCursor, QueryCursorOptions, QueryCursorState, StreamingIterator as _, Tree};

use crate::code_bounds::Plain;

/// A part of the text in one capture, by its place in `names`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) name: u16,
}

#[derive(Debug, Default)]
pub(crate) struct Spans {
    /// In order, none over another.
    runs: Vec<Run>,
    names: Vec<SharedString>,
}

impl Spans {
    /// From runs in order, none over another, each of a name in `names` (`code_wire` looks).
    pub(crate) fn of(runs: Vec<Run>, names: Vec<SharedString>) -> Self {
        Self { runs, names }
    }

    pub(crate) fn parts(&self) -> (&[Run], &[SharedString]) {
        (&self.runs, &self.names)
    }

    fn place(&mut self, name: SharedString) -> u16 {
        let at = self.names.iter().position(|held| *held == name).unwrap_or_else(|| {
            self.names.push(name);
            self.names.len() - 1
        });
        u16::try_from(at).unwrap_or(u16::MAX)
    }

    /// The strings and comments within `part`.
    pub(crate) fn quoted(&self, part: Range<usize>) -> Vec<(Range<usize>, SyntaxContext)> {
        let context = |run: &Run| {
            let name = self.names.get(usize::from(run.name))?;
            let context = match name.split('.').next()? {
                "string" => SyntaxContext::String,
                "comment" => SyntaxContext::Comment,
                _ => return None,
            };
            Some(((run.start as usize).max(part.start)..(run.end as usize).min(part.end), context))
        };
        let first = self.runs.partition_point(|run| run.end as usize <= part.start);
        self.runs.iter().skip(first).take_while(|run| (run.start as usize) < part.end).filter_map(context).collect()
    }

    #[cfg(test)]
    pub(crate) fn of_every_other_byte(length: usize, name: &'static str) -> Spans {
        let runs = (0..length as u32).step_by(2).map(|start| Run { start, end: start + 1, name: 0 }).collect();
        Spans { runs, names: vec![name.into()] }
    }

    /// Puts in the runs of `inner`, which lie where these have none.
    pub(crate) fn add(&mut self, inner: Spans) {
        // One place for a name, however many parts have it: the answer of the child holds only so many.
        let places: Vec<u16> = inner.names.into_iter().map(|name| self.place(name)).collect();
        let at = inner.runs.first().map_or(0, |first| self.runs.partition_point(|run| run.start < first.start));
        self.runs.splice(at..at, inner.runs.into_iter().filter_map(|run| Some(Run { name: *places.get(usize::from(run.name))?, ..run })));
    }

    /// Styles that cover `part`, with what `theme` says of each name now.
    pub(crate) fn styles(&self, part: Range<usize>, theme: &dyn HighlightStyleResolver) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut styles = Vec::new();
        let mut at = part.start;
        let first = self.runs.partition_point(|run| run.end as usize <= part.start);
        for run in self.runs.iter().skip(first).take_while(|run| (run.start as usize) < part.end) {
            let (start, end) = ((run.start as usize).max(at), (run.end as usize).min(part.end));
            if start > at {
                styles.push((at..start, HighlightStyle::default()));
            }
            let style = self.names.get(usize::from(run.name)).and_then(|name| theme.style(name));
            styles.push((start..end, style.unwrap_or_default()));
            at = end;
        }
        if at < part.end {
            styles.push((at..part.end, HighlightStyle::default()));
        }
        styles
    }
}

/// The runs of captures that lie one inside another: the inner one has its place, and of two on the same place the
/// later one.
fn flat(mut found: Vec<Run>) -> Vec<Run> {
    // Stable: captures of one place stay in the order they came.
    found.sort_by_key(|run| (run.start, std::cmp::Reverse(run.end)));
    let mut runs: Vec<Run> = Vec::with_capacity(found.len());
    // The captures that are open at `at`, the innermost last.
    let mut open: Vec<Run> = Vec::new();
    let mut at = 0;
    let mut close = |open: &mut Vec<Run>, at: &mut u32, to: u32| {
        while let Some(inner) = open.last().copied() {
            let end = inner.end.min(to);
            if end > *at {
                runs.push(Run { start: *at, end, name: inner.name });
                *at = end;
            }
            if inner.end > to {
                break;
            }
            open.pop();
        }
    };
    for run in found {
        close(&mut open, &mut at, run.start);
        at = run.start;
        open.push(run);
    }
    close(&mut open, &mut at, u32::MAX);
    runs
}

/// The query of each grammar, compiled once on a thread.
fn query(grammar: &str) -> Option<Rc<Query>> {
    thread_local! {
        static QUERIES: RefCell<HashMap<String, Option<Rc<Query>>>> = RefCell::default();
    }
    QUERIES.with(|queries| {
        let compile = || {
            let config = LanguageRegistry::singleton().language(grammar)?;
            Query::new(config.language.as_ref()?, &config.highlights).ok().map(Rc::new)
        };
        queries.borrow_mut().entry(grammar.to_owned()).or_insert_with(compile).clone()
    })
}

/// A name neither theme styles is left out, so that it does not hide the colour of what is around it. The child does
/// not know which of the two the app shows.
fn styled(name: &str) -> bool {
    HighlightTheme::default_dark().style(name).is_some() || HighlightTheme::default_light().style(name).is_some()
}

/// The colours of `tree`, the tree of `text` read as `grammar`, or `TooSlow` once `deadline` is past.
pub(crate) fn coloured(grammar: &str, tree: &Tree, text: &str, deadline: Instant) -> Result<Spans, Plain> {
    let Some(query) = query(grammar) else { return Ok(Spans::default()) };
    let names: Vec<SharedString> = query.capture_names().iter().map(|name| (*name).to_owned().into()).collect();
    let shown: Vec<bool> = names.iter().map(|name| styled(name)).collect();
    let (found, late) = captured(&query, tree, text, &shown, deadline);
    if late || Instant::now() >= deadline {
        return Err(Plain::TooSlow);
    }
    Ok(Spans { runs: flat(found), names })
}

/// The captures of `query` that are `shown`, and whether it was stopped at `deadline`.
fn captured(query: &Query, tree: &Tree, text: &str, shown: &[bool], deadline: Instant) -> (Vec<Run>, bool) {
    let mut late = false;
    let mut progress = |_: &QueryCursorState| {
        late = Instant::now() >= deadline;
        if late {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let mut found = Vec::new();
    let mut last = None;
    let mut cursor = QueryCursor::new();
    let options = QueryCursorOptions::new().progress_callback(&mut progress);
    let mut matches = cursor.matches_with_options(query, tree.root_node(), text.as_bytes(), options);
    while let Some(matched) = matches.next() {
        for capture in matched.captures() {
            let place = capture.node.byte_range();
            // Of captures of one place that come one after another the first counts, as in the Kit.
            if last.replace(place.clone()) == Some(place.clone()) || shown.get(capture.index as usize) != Some(&true) {
                continue;
            }
            let (Ok(start), Ok(end), Ok(name)) = (place.start.try_into(), place.end.try_into(), capture.index.try_into()) else {
                continue;
            };
            found.push(Run { start, end, name });
        }
    }
    drop(matches);
    (found, late)
}

/// Takes down the names the Kit asks for, and answers each with its place.
struct Named {
    names: Mutex<Vec<SharedString>>,
}

impl HighlightStyleResolver for Named {
    fn style(&self, name: &str) -> Option<HighlightStyle> {
        if !styled(name) {
            return None;
        }
        let mut names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        let at = names.iter().position(|held| held == name).unwrap_or_else(|| {
            names.push(name.to_owned().into());
            names.len() - 1
        });
        // A place in a field no theme here sets: it comes back with the run.
        Some(HighlightStyle { fade_out: Some(at as f32), ..HighlightStyle::default() })
    }
}

/// The colours of a text whose grammar hands parts to another, which only the Kit's highlighter does. It cannot be
/// stopped: such a text is small (`MAX_MACRO_BYTES`, the Markdown limit) and of a shape that is quick to colour.
pub(crate) fn coloured_by_the_kit(parser: &SyntaxHighlighter, length: usize) -> Spans {
    let named = Named { names: Mutex::default() };
    let runs = parser
        .styles(&(0..length), &named)
        .into_iter()
        .filter_map(|(part, style)| {
            Some(Run { start: part.start.try_into().ok()?, end: part.end.try_into().ok()?, name: style.fade_out? as u16 })
        })
        .collect();
    Spans { runs, names: named.names.into_inner().unwrap_or_else(PoisonError::into_inner) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(start: u32, end: u32, name: u16) -> Run {
        Run { start, end, name }
    }

    #[test]
    fn an_inner_capture_has_its_place_in_the_one_around_it() {
        let found = vec![run(0, 10, 0), run(2, 4, 1), run(4, 6, 2), run(12, 14, 3), run(12, 14, 4)];
        let flat = flat(found);
        assert_eq!(flat, [run(0, 2, 0), run(2, 4, 1), run(4, 6, 2), run(6, 10, 0), run(12, 14, 4)]);
    }

    /// The query itself ends at the deadline: it does not run on to be thrown away.
    #[test]
    fn a_query_past_its_time_is_stopped_before_its_end() {
        crate::grammars::register_grammars();
        let text = "let a = \"b\";\n".repeat(20_000);
        let mut parser = SyntaxHighlighter::new("rust");
        assert!(parser.update(None, &gpui_component::Rope::from_str(&text), None));
        let (Some(query), Some(tree)) = (query("rust"), parser.tree()) else { panic!("no tree") };
        let shown = vec![true; query.capture_names().len()];
        let ample = Instant::now() + std::time::Duration::from_secs(60);
        let (all, late) = captured(&query, tree, &text, &shown, ample);
        assert!(!late && all.len() > 40_000, "{}", all.len());
        let (some, late) = captured(&query, tree, &text, &shown, Instant::now());
        assert!(late && some.len() < all.len() / 10, "{}", some.len());
        assert_eq!(coloured("rust", tree, &text, Instant::now()).err(), Some(Plain::TooSlow));
    }

    #[test]
    fn only_the_runs_of_the_part_asked_for_come_and_they_cover_it() {
        let spans = Spans { runs: vec![run(0, 2, 0), run(4, 8, 0), run(20, 30, 0)], names: vec!["keyword".into()] };
        let theme = HighlightTheme::default_dark();
        let parts: Vec<_> = spans.styles(6..12, &*theme).into_iter().map(|(part, style)| (part, style.color.is_some())).collect();
        assert_eq!(parts, [(6..8, true), (8..12, false)]);
    }
}

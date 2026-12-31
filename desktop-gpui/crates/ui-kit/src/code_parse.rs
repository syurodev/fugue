//! The colours of the Code slot: the editor's highlighter, which parses a file beside the UI thread. The editor draws
//! the text plain at once and the colours come in when the parse is done; the lines do not move (FUG-714).

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, HighlightStyle, SharedString, Task, Window};
use gpui_base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, InputHighlighterFactory, SyntaxContext,
};
use gpui_component::highlighter::SyntaxHighlighter;
use gpui_component::Rope;

use crate::code_bounds::{allowed, Plain, MAX_FILE_BYTES};
use crate::code_colors::{plain_shape, MAX_CHILDREN};
use crate::code_cut::{cut, Cut};
use crate::code_folds::folds;
use crate::code_spans::{coloured, coloured_by_the_kit, Spans};
use crate::code_worker::run;
use crate::grammars::{parser_name, RUST_WITH_MACROS};

/// Parsing and colouring a file that take longer together are given up and the file stays plain: both ask the time
/// as they go and stop, so their thread is free again.
/// A test's answer does not hang on the real time.
const BUDGET: Duration = Duration::from_secs(if cfg!(test) { 3600 } else { 2 });
/// The longest wait between two looks for a parse that is not done. The thread that parses wakes nothing of the UI's:
/// the UI thread looks, soon at first.
const LONGEST_WAIT: Duration = Duration::from_millis(32);

/// Why the file of an editor has no colours, for the line under it.
pub(crate) type Why = Rc<Cell<Option<Plain>>>;

/// A file that was read.
struct Done {
    spans: Spans,
    cut: Cut<'static>,
    folds: Vec<FoldRange>,
}

fn parse(grammar: &str, text: &str, budget: Duration) -> Result<Done, Plain> {
    let cut = cut(text);
    allowed(grammar, &cut.text, MAX_FILE_BYTES)?;
    let deadline = Instant::now() + budget;
    let name = parser_name(grammar, cut.text.len());
    let mut parser = SyntaxHighlighter::new(name);
    if !parser.update(None, &Rope::from_str(&cut.text), Some(budget)) {
        return Err(Plain::TooSlow);
    }
    // A grammar that hands parts to another is coloured by the Kit, which cannot be stopped: its shape is bounded as a
    // block's is. Any other is stopped by the time, so only its depth is bounded.
    let by_the_kit = name == RUST_WITH_MACROS || name == "markdown";
    if !plain_shape(&parser, if by_the_kit { MAX_CHILDREN } else { usize::MAX }) {
        return Err(Plain::Shape);
    }
    let spans = match parser.tree() {
        Some(tree) if !by_the_kit => coloured(name, tree, &cut.text, deadline)?,
        _ => coloured_by_the_kit(&parser, cut.text.len()),
    };
    let folds = folds(&parser, &cut.text);
    Ok(Done { spans, cut: cut.into_owned(), folds })
}

/// A newer text, or the end of the editor, drops what is waited for: a parse not yet started never does.
struct Waiting {
    dropped: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Held {
    done: Option<Done>,
    /// Up to here the file read is the file shown: past it, a newer text has no colours until it is read.
    same: usize,
}

struct FileColours {
    grammar: SharedString,
    why: Why,
    held: Rc<RefCell<Held>>,
    text: Arc<str>,
    waiting: Option<Waiting>,
}

/// The highlighters of one editor: one for each grammar it is set to, and none for `text`.
pub(crate) fn highlighters(why: Why) -> InputHighlighterFactory {
    Rc::new(move |language| {
        why.set(None);
        let colours =
            FileColours { grammar: language.to_owned().into(), why: why.clone(), held: Rc::default(), text: "".into(), waiting: None };
        (language != "text").then(|| Box::new(colours) as Box<dyn InputHighlighter>)
    })
}

/// The length of what `one` and `other` start with alike, in whole characters.
fn alike(one: &str, other: &str) -> usize {
    let mut same = one.bytes().zip(other.bytes()).take_while(|(one, other)| one == other).count();
    while !one.is_char_boundary(same) {
        same -= 1;
    }
    same
}

/// Reads `text` on a thread of the worker, at most once.
fn read(grammar: SharedString, text: Arc<str>, dropped: Arc<AtomicBool>) -> Receiver<Result<Done, Plain>> {
    let (answer, answered) = channel();
    run(Box::new(move || {
        if !dropped.load(Ordering::Relaxed) {
            drop(answer.send(parse(&grammar, &text, BUDGET)));
        }
    }));
    answered
}

impl InputHighlighter for FileColours {
    fn language(&self) -> SharedString {
        self.grammar.clone()
    }

    fn update(&mut self, _: Option<InputEdit>, text: &Rope, _: bool, window: &mut Window, cx: &mut Context<EditorState>) {
        let text: Arc<str> = text.to_string().into();
        if text == self.text {
            return;
        }
        {
            let mut held = self.held.borrow_mut();
            held.same = held.same.min(alike(&self.text, &text));
        }
        self.text = text.clone();
        let dropped = Arc::new(AtomicBool::new(false));
        let answered = read(self.grammar.clone(), text.clone(), dropped.clone());
        let (held, why, length) = (self.held.clone(), self.why.clone(), text.len());
        let task = cx.spawn_in(window, async move |state, cx| {
            let mut wait = Duration::from_millis(4);
            let read = loop {
                match answered.try_recv() {
                    Ok(read) => break read,
                    Err(TryRecvError::Disconnected) => return,
                    Err(TryRecvError::Empty) => cx.background_executor().timer(wait).await,
                }
                wait = (wait * 2).min(LONGEST_WAIT);
            };
            let folds = match read {
                Ok(done) => {
                    let folds = done.folds.clone();
                    *held.borrow_mut() = Held { done: Some(done), same: length };
                    why.set(None);
                    folds
                }
                Err(plain) => {
                    *held.borrow_mut() = Held::default();
                    why.set(Some(plain));
                    Vec::new()
                }
            };
            state
                .update(cx, |state, cx| {
                    state.apply_highlighter_fold_candidates(folds, cx);
                    cx.notify();
                })
                .ok();
        });
        self.waiting = Some(Waiting { dropped, _task: task });
    }

    fn styles(&self, range: &Range<usize>, resolver: &dyn HighlightStyleResolver) -> Vec<(Range<usize>, HighlightStyle)> {
        let held = self.held.borrow();
        let end = range.end.min(held.same);
        let mut styles = match &held.done {
            Some(done) if range.start < end => {
                let part = done.cut.part(range.start..end);
                done.cut.spread(done.spans.styles(part, resolver), range.start..end)
            }
            _ => Vec::new(),
        };
        let covered = styles.last().map_or(range.start, |(part, _)| part.end);
        if covered < range.end {
            styles.push((covered..range.end, HighlightStyle::default()));
        }
        styles
    }

    fn fold_ranges(&self, text: &Rope) -> Vec<FoldRange> {
        let held = self.held.borrow();
        let done = held.done.as_ref().filter(|_| held.same == text.len());
        done.map_or_else(Vec::new, |done| done.folds.clone())
    }

    /// Never left to the language's own reader, which would parse on the UI thread.
    fn syntax_contexts(&self, _: &Range<usize>) -> Option<Vec<(Range<usize>, SyntaxContext)>> {
        Some(Vec::new())
    }
}

#[cfg(test)]
#[path = "code_parse_tests.rs"]
mod tests;

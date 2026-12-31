//! The colours of the Code slot: the editor's highlighter. The text is drawn plain at once and the colours come in when
//! the child has read the file (FUG-714); the lines do not move.
//!
//! The Kit makes a new highlighter at every `set_value`, so what was read lives in [`Colours`], which the editor's
//! owner holds and every highlighter of it shares: the same text is read once, and a newer one keeps the colours above
//! its change until its own are there.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Context, HighlightStyle, SharedString, Subscription, Task, Window};
use gpui_base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, InputHighlighterFactory, SyntaxContext,
    TextDecorationCollection,
};
use gpui_component::{ActiveTheme as _, Rope, Theme};

use crate::code_bounds::{allowed, Plain, MAX_FILE_BYTES};
use crate::code_cut::{cut, Cut};
use crate::code_long::{long_lines, marks};
use crate::code_remote::{ask, ColourAnswer, ColourStop};
use crate::code_spans::Spans;
use crate::code_wire::{read_answer, request};
use crate::grammars::register_grammars;

/// The child's own time, under the app's limit for it, so that a slow file is mostly said by the child and leaves it
/// alive. A test's answer does not hang on the real time.
const BUDGET: Duration = Duration::from_millis(if cfg!(test) { 3_600_000 } else { 1_800 });
/// The longest wait between two looks for an answer. What reads the file wakes nothing of the UI's: the UI thread
/// looks, soon at first.
const LONGEST_WAIT: Duration = Duration::from_millis(32);
/// The texts that gave no colours and are remembered.
const REFUSED: usize = 256;

thread_local! {
    /// By grammar and text: a text that took too long or too much is not tried again.
    static GIVEN_UP: RefCell<HashMap<u64, Plain>> = RefCell::default();
}

/// A file that was read.
struct Done {
    spans: Spans,
    cut: Cut<'static>,
    folds: Vec<FoldRange>,
    /// The bytes of the text that was read.
    length: usize,
    /// The lines that are coloured by decorations (`code_long`).
    long: Vec<Range<usize>>,
}

/// A newer text, or the end of the editor, drops what is waited for: a read not yet started never starts, one that runs
/// is ended.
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
    grammar: SharedString,
    /// The text shown, which is read or being read.
    text: Arc<str>,
    done: Option<Done>,
    /// Up to here the file read is the file shown: past it, a newer text has no colours until it is read.
    same: usize,
    waiting: Option<Waiting>,
}

/// What one editor knows of its file.
#[derive(Default)]
pub(crate) struct Colours {
    held: RefCell<Held>,
    /// Why the file has no colours, for the line under it.
    why: Cell<Option<Plain>>,
    /// The one set of decorations of the editor, for its long lines.
    long: RefCell<Option<TextDecorationCollection>>,
    /// Decorations hold colours, so they are made again when the theme changes.
    themed: RefCell<Option<Subscription>>,
}

impl Colours {
    pub(crate) fn why(&self) -> Option<Plain> {
        self.why.get()
    }
}

/// Sets the decorations of the long lines to what was read of the text shown, in the theme of now. Not to be called
/// while the editor is being updated.
fn redraw(colours: &Weak<Colours>, cx: &mut App) {
    let Some(colours) = colours.upgrade() else { return };
    let Some(collection) = colours.long.borrow().clone() else { return };
    let held = colours.held.borrow();
    let theme = cx.theme().highlight_theme.clone();
    let set = held.done.as_ref().map(|done| marks(&done.long, &done.spans, &done.cut, held.same, &*theme));
    collection.set(set.unwrap_or_default(), cx);
}

struct FileColours {
    grammar: SharedString,
    colours: Rc<Colours>,
}

/// The highlighters of one editor: one for each grammar it is set to, and none for `text`.
pub(crate) fn highlighters(colours: Rc<Colours>) -> InputHighlighterFactory {
    Rc::new(move |language| {
        if language == "text" {
            colours.why.set(None);
            return None;
        }
        let highlighter = FileColours { grammar: language.to_owned().into(), colours: colours.clone() };
        Some(Box::new(highlighter) as Box<dyn InputHighlighter>)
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

fn key(grammar: &str, text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    (grammar, text).hash(&mut hasher);
    hasher.finish()
}

/// Has `text` read, off the UI thread.
fn read(grammar: SharedString, text: Arc<str>, dropped: Arc<AtomicBool>) -> Receiver<Result<Done, Plain>> {
    register_grammars();
    let (send, answered) = channel();
    let none = send.clone();
    let taken = ask(Box::new(move || {
        if dropped.load(Ordering::Relaxed) {
            return None;
        }
        let cut = cut(&text).into_owned();
        if let Err(plain) = allowed(&grammar, &cut.text, MAX_FILE_BYTES) {
            let _ = send.send(Err(plain));
            return None;
        }
        let bytes = request(&grammar, BUDGET, &cut.text);
        let take: ColourAnswer = Box::new(move |answer| {
            let (read, right) = match answer.map(|bytes| read_answer(&bytes, &cut.text)) {
                Ok(Some(read)) => (read, true),
                Ok(None) => (Err(Plain::Failed), false),
                Err(ColourStop::TooSlow) => (Err(Plain::TooSlow), true),
                Err(ColourStop::TooMuchMemory) => (Err(Plain::TooMuchMemory), true),
                Err(ColourStop::Failed) => (Err(Plain::Failed), true),
            };
            let done = read.map(|parsed| Done {
                spans: parsed.spans,
                long: long_lines(&text, &cut),
                cut,
                folds: parsed.folds,
                length: text.len(),
            });
            let _ = send.send(done);
            right
        });
        Some((bytes, take, dropped))
    }));
    if !taken {
        let _ = none.send(Err(Plain::Failed));
    }
    answered
}

impl InputHighlighter for FileColours {
    fn language(&self) -> SharedString {
        self.grammar.clone()
    }

    fn update(&mut self, _: Option<InputEdit>, text: &Rope, _: bool, window: &mut Window, cx: &mut Context<EditorState>) {
        let text: Arc<str> = text.to_string().into();
        let mut held = self.colours.held.borrow_mut();
        // The editor is being updated here: what it draws of long lines is set after it. For the same text too: the Kit
        // stretches the decorations of the buffer it replaced over all of the new one.
        let weak = Rc::downgrade(&self.colours);
        cx.defer(move |cx| redraw(&weak, cx));
        if held.grammar == self.grammar && held.text == text {
            return;
        }
        held.same = if held.grammar == self.grammar { held.same.min(alike(&held.text, &text)) } else { 0 };
        (held.grammar, held.text, held.waiting) = (self.grammar.clone(), text.clone(), None);
        let weak = Rc::downgrade(&self.colours);
        self.colours.themed.borrow_mut().get_or_insert_with(|| {
            cx.observe_global::<Theme>(move |_, cx| {
                let weak = weak.clone();
                cx.defer(move |cx| redraw(&weak, cx));
            })
        });
        let asked = key(&self.grammar, &text);
        if let Some(plain) = GIVEN_UP.with(|given_up| given_up.borrow().get(&asked).copied()) {
            (held.done, held.same) = (None, 0);
            self.colours.why.set(Some(plain));
            return;
        }
        let dropped = Arc::new(AtomicBool::new(false));
        let answered = read(self.grammar.clone(), text.clone(), dropped.clone());
        let (colours, length) = (Rc::downgrade(&self.colours), text.len());
        let task = cx.spawn_in(window, async move |state, cx| {
            let mut wait = Duration::from_millis(4);
            let read = loop {
                match answered.try_recv() {
                    Ok(read) => break Some(read),
                    Err(TryRecvError::Disconnected) => break None,
                    Err(TryRecvError::Empty) => cx.background_executor().timer(wait).await,
                }
                wait = (wait * 2).min(LONGEST_WAIT);
            };
            let Some(colours) = colours.upgrade() else { return };
            let folds = {
                let mut held = colours.held.borrow_mut();
                match read {
                    Some(Ok(done)) => {
                        let folds = done.folds.clone();
                        (held.done, held.same) = (Some(done), length);
                        colours.why.set(None);
                        folds
                    }
                    Some(Err(plain)) => {
                        // Only what the text itself did is remembered. A read that failed may work the next time the
                        // text is put in.
                        if matches!(plain, Plain::TooSlow | Plain::TooMuchMemory) {
                            GIVEN_UP.with(|given_up| {
                                let mut given_up = given_up.borrow_mut();
                                if given_up.len() >= REFUSED {
                                    given_up.clear();
                                }
                                given_up.insert(asked, plain);
                            });
                        }
                        if plain == Plain::Failed {
                            held.text = "".into();
                        }
                        (held.done, held.same) = (None, 0);
                        colours.why.set(Some(plain));
                        Vec::new()
                    }
                    // Dropped unread, as at the vault's lock: the next time this text is put in, it is asked again.
                    None => {
                        held.text = "".into();
                        return;
                    }
                }
            };
            let lines = colours.held.borrow().done.as_ref().is_some_and(|done| !done.long.is_empty());
            state
                .update(cx, |state, cx| {
                    if lines && colours.long.borrow().is_none() {
                        *colours.long.borrow_mut() = Some(state.create_decorations_collection(Vec::new(), cx));
                    }
                    state.apply_highlighter_fold_candidates(folds, cx);
                    cx.notify();
                })
                .ok();
            let weak = Rc::downgrade(&colours);
            cx.update(|_, cx| redraw(&weak, cx)).ok();
        });
        held.waiting = Some(Waiting { dropped, _task: task });
    }

    fn styles(&self, range: &Range<usize>, resolver: &dyn HighlightStyleResolver) -> Vec<(Range<usize>, HighlightStyle)> {
        let held = self.colours.held.borrow();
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
        let held = self.colours.held.borrow();
        // The whole of what was read: a text cut short is its beginning, and has not its folds.
        let done = held.done.as_ref().filter(|done| held.same == text.len() && done.length == text.len());
        done.map_or_else(Vec::new, |done| done.folds.clone())
    }

    /// The strings and comments of what was read, for the matching of brackets. Never left to the language's own
    /// reader, which would parse on the UI thread.
    fn syntax_contexts(&self, range: &Range<usize>) -> Option<Vec<(Range<usize>, SyntaxContext)>> {
        let held = self.colours.held.borrow();
        let end = range.end.min(held.same);
        let found = held.done.as_ref().filter(|_| range.start < end).map(|done| {
            let part = done.cut.part(range.start..end);
            done.cut.spread(done.spans.quoted(part), range.start..end)
        });
        Some(found.unwrap_or_default())
    }
}

#[cfg(test)]
#[path = "code_file_tests.rs"]
mod tests;

//! The highlighter as the app has it: through `set_value`, at which the Kit makes a new one.

use gpui::prelude::*;
use gpui::{div, Entity, Render, TestAppContext, VisualTestContext};
use gpui_component::highlighter::HighlightTheme;

use super::*;
use crate::code_remote::{held, ColourJob};
use crate::CodeText;

const FIRST: &str = "let a = 1;\nlet b = \"two\"; // three\n";
const SECOND: &str = "let a = 1;\nfn c() {}\n";

struct Host(Option<CodeText>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(gpui::px(600.0)).children(self.0.as_ref().map(|text| text.view("file")))
    }
}

struct Editing<'a> {
    host: Entity<Host>,
    colours: Rc<Colours>,
    cx: &'a mut VisualTestContext,
}

impl Editing<'_> {
    /// An editor of `text`, whose job waits.
    fn open<'a>(text: &str, cx: &'a mut TestAppContext) -> Editing<'a> {
        Self::open_as("rust", text, cx)
    }

    fn open_as<'a>(grammar: &'static str, text: &str, cx: &'a mut TestAppContext) -> Editing<'a> {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::apply(gpui_component::ThemeMode::Dark, cx);
        });
        held::start();
        let (host, cx) = cx.add_window_view(|_, _| Host(None));
        let colours = host.update_in(cx, |host, window, cx| {
            let text = CodeText::new(grammar, text, 0, window, cx);
            let colours = text.colours.clone();
            host.0 = Some(text);
            colours
        });
        let mut editing = Editing { host, colours, cx };
        editing.frame();
        editing
    }

    fn frame(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    fn put(&mut self, text: &str) {
        self.host.update_in(self.cx, |host, window, cx| host.0.iter().for_each(|held| held.set(text, 0, window, cx)));
        self.frame();
    }

    /// The UI thread looks for an answer on its own clock.
    fn look(&mut self) {
        self.cx.executor().advance_clock(LONGEST_WAIT);
        self.frame();
    }

    fn read(&mut self, jobs: Vec<ColourJob>) {
        jobs.into_iter().for_each(held::run);
        self.look();
    }

    /// Answers each job with `answer`, and says what the taker said of it.
    fn answer(&mut self, answer: Result<Vec<u8>, ColourStop>) -> Vec<bool> {
        let said = held::take().into_iter().filter_map(|job| job()).map(|(_, take, _)| take(answer.clone())).collect();
        self.look();
        said
    }

    fn highlighter(&self) -> FileColours {
        FileColours { grammar: "rust".into(), colours: self.colours.clone() }
    }

    fn runs(&self, length: usize) -> Vec<(Range<usize>, HighlightStyle)> {
        self.highlighter().styles(&(0..length), &*HighlightTheme::default_dark())
    }

    fn decorated(&mut self) -> Vec<Range<usize>> {
        let long = self.colours.long.borrow().clone();
        long.map_or_else(Vec::new, |long| self.cx.update(|_, cx| long.get_ranges(cx)))
    }

    fn coloured(&self, length: usize) -> bool {
        self.runs(length).iter().any(|(_, style)| style.color.is_some())
    }
}

#[gpui::test]
fn a_file_is_plain_until_it_is_read_and_is_read_once(cx: &mut TestAppContext) {
    let mut editing = Editing::open(FIRST, cx);
    assert_eq!(editing.runs(FIRST.len()), [(0..FIRST.len(), HighlightStyle::default())]);
    // "Nothing" and not "not known", on which the editor would ask the language's own reader, on the UI thread.
    assert_eq!(editing.highlighter().syntax_contexts(&(0..FIRST.len())), Some(Vec::new()));
    let jobs = held::take();
    assert_eq!(jobs.len(), 1);
    editing.read(jobs);
    assert!(editing.coloured(FIRST.len()));
    editing.put(FIRST);
    assert!(held::take().is_empty() && editing.coloured(FIRST.len()));
}

#[gpui::test]
fn a_newer_text_keeps_the_colours_above_the_change_and_drops_the_older_read(cx: &mut TestAppContext) {
    let mut editing = Editing::open(FIRST, cx);
    editing.read(held::take());
    editing.put(SECOND);
    // "let a = 1;\n" is the same in both.
    let runs = editing.runs(SECOND.len());
    assert!(editing.coloured(SECOND.len()));
    assert!(runs.last().is_some_and(|(run, style)| run.start <= 11 && *style == HighlightStyle::default()), "{runs:?}");
    let older = held::take();
    assert_eq!(older.len(), 1);
    let third = "// d\n";
    editing.put(third);
    let newer = held::take();
    // The older one is no longer wanted, so nothing is made of it.
    assert!(older.into_iter().all(|job| job().is_none()));
    editing.read(newer);
    assert!(editing.coloured(third.len()));
}

#[gpui::test]
fn the_strings_and_comments_are_said_for_the_brackets(cx: &mut TestAppContext) {
    let mut editing = Editing::open(FIRST, cx);
    editing.read(held::take());
    let found = editing.highlighter().syntax_contexts(&(0..FIRST.len())).unwrap_or_default();
    let of = |wanted: SyntaxContext| found.iter().find(|(_, context)| *context == wanted).map(|(part, _)| &FIRST[part.clone()]);
    assert_eq!(of(SyntaxContext::String), Some("\"two\""));
    assert_eq!(of(SyntaxContext::Comment), Some("// three"));
}

#[gpui::test]
fn a_text_given_up_is_not_asked_again_and_the_line_stays_while_the_next_is_read(cx: &mut TestAppContext) {
    let mut editing = Editing::open(FIRST, cx);
    assert_eq!(editing.answer(Err(ColourStop::TooSlow)), [true]);
    assert_eq!(editing.colours.why(), Some(Plain::TooSlow));
    editing.put(SECOND);
    assert_eq!(editing.colours.why(), Some(Plain::TooSlow));
    editing.read(held::take());
    assert_eq!(editing.colours.why(), None);
    editing.put(FIRST);
    assert!(held::take().is_empty());
    assert_eq!(editing.colours.why(), Some(Plain::TooSlow));
}

#[gpui::test]
fn an_answer_that_cannot_be_right_leaves_the_file_plain_and_is_said_so(cx: &mut TestAppContext) {
    let mut editing = Editing::open(FIRST, cx);
    assert_eq!(editing.answer(Ok(vec![200])), [false]);
    assert_eq!(editing.colours.why(), Some(Plain::Failed));
    assert!(!editing.coloured(FIRST.len()));
    // Not remembered: the text is asked again when it is put in again, here or in another slot.
    editing.put(FIRST);
    let jobs = held::take();
    assert_eq!(jobs.len(), 1);
    editing.read(jobs);
    assert!(editing.coloured(FIRST.len()) && editing.colours.why().is_none());
}

/// As at the vault's lock.
#[gpui::test]
fn a_job_dropped_unread_is_asked_again_when_the_text_is_put_in_again(cx: &mut TestAppContext) {
    let mut editing = Editing::open(FIRST, cx);
    drop(held::take());
    editing.look();
    assert_eq!(editing.colours.why(), None);
    editing.put(FIRST);
    assert_eq!(held::take().len(), 1);
}

/// The flag of the one job that waits, as what runs the child gets it.
fn dropped_flag() -> Arc<AtomicBool> {
    let Some((_, _, dropped)) = held::take().pop().and_then(|job| job()) else { panic!("no job") };
    dropped
}

#[gpui::test]
fn a_newer_text_and_the_end_of_the_slot_end_the_read(cx: &mut TestAppContext) {
    let mut editing = Editing::open(FIRST, cx);
    let first = dropped_flag();
    assert!(!first.load(Ordering::Relaxed));
    editing.put(SECOND);
    assert!(first.load(Ordering::Relaxed));
    let second = dropped_flag();
    assert!(!second.load(Ordering::Relaxed));
    let Editing { host, colours, cx } = editing;
    drop(colours);
    host.update(cx, |host, cx| {
        host.0 = None;
        cx.notify();
    });
    for _ in 0..2 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }
    assert!(second.load(Ordering::Relaxed));
}

#[gpui::test]
fn a_file_cut_short_has_none_of_the_folds_of_the_longer_one(cx: &mut TestAppContext) {
    let whole = "fn a() {\n    b();\n}\n\nfn c() {\n    d();\n}\n";
    let mut editing = Editing::open(whole, cx);
    editing.read(held::take());
    assert_eq!(editing.highlighter().fold_ranges(&Rope::from_str(whole)).len(), 2);
    let short = &whole[..whole.len() / 2];
    editing.put(short);
    assert!(editing.highlighter().fold_ranges(&Rope::from_str(short)).is_empty());
    drop(held::take());
}

#[gpui::test]
fn a_file_says_why_it_is_plain_when_nothing_can_read_it(cx: &mut TestAppContext) {
    let mut editing = Editing::open(FIRST, cx);
    drop(held::take());
    held::refuse();
    editing.put(SECOND);
    editing.look();
    assert_eq!(editing.colours.why(), Some(Plain::Failed));
}

/// One set for the editor: it follows the text and the theme, and nothing is left of an older one.
#[gpui::test]
fn a_line_of_a_long_font_is_coloured_by_one_set_of_decorations(cx: &mut TestAppContext) {
    let blob = "d09GMgABAAAAA/IoABAAAAAC+Nw8AAPHC//AAB".repeat(800);
    let font = format!("a {{ src: url(data:x;base64,{blob}); margin: 4px }}\n");
    let mut editing = Editing::open_as("css", &font, cx);
    editing.read(held::take());
    let first = editing.decorated();
    assert!(first.iter().any(|range| range.start > font.len() - 20), "{first:?}");

    let long = editing.colours.long.borrow().clone();
    editing.cx.update(|_, cx| long.iter().for_each(|long| long.clear(cx)));
    editing.cx.update(|_, cx| crate::apply(gpui_component::ThemeMode::Light, cx));
    editing.frame();
    assert_eq!(editing.decorated(), first);

    // The same text set again: the Kit stretches the decorations of the replaced buffer over all of it.
    editing.put(&font);
    assert_eq!(editing.decorated(), first);
    assert!(held::take().is_empty());

    // Another text has none of them at once, before it is read.
    editing.put("b { margin: 0 }\n");
    assert!(editing.decorated().is_empty());
    drop(held::take());
}

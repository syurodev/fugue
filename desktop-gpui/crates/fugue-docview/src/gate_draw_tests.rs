//! The hostile texts of a message, drawn each in a process of its own: a draw that overflows ends that process only.

use std::process::Command;

use gpui::{div, prelude::*, Context, Render, SharedString, TestAppContext, Window};
use gpui_component::text::{TextView, TextViewState};

use crate::depth::{self, counted, EMPHASIS, PARSES};
use crate::gate_tests::{generics, split_span};
use crate::html::{tags, TAGS};
use crate::linking::tests::{answer_one, asked, holding};

/// Set for the child process: which text it draws.
const CHILD: &str = "FUGUE_DRAW_MESSAGE";
/// What else it can be told to do: walk a growing message, or only parse the text of the number that follows.
const WALK: &str = "walk";
const PARSE: &str = "parse ";
pub(crate) const WRITTEN: &str = "shown as written";

pub(crate) fn around(open: &str, close: &str, deep: usize) -> String {
    format!("{}x{}", open.repeat(deep), close.repeat(deep))
}

/// `*a *a x a* a*`, `deep` levels of it.
pub(crate) fn nested(deep: usize) -> String {
    around("*a ", " a*", deep)
}

/// Texts whose draw overflows the stack of the bare Kit 1.2.0.
pub(crate) fn overflowing() -> Vec<String> {
    let (label, short) = (nested(5000), nested(3000));
    vec![
        around("<div>", "</div>", 2400),
        around("<ul><li>", "</li></ul>", 600),
        format!("<div>\n{}", "<span><div></span>".repeat(600)),
        "<div></x>".repeat(2400),
        format!("<pre>\n\n{}", "<span>\n\n".repeat(600)),
        "<div =\">".repeat(600),
        "<!-- a --!><span>".repeat(600),
        format!("<div>\n{}x", "<div>".repeat(13_000)),
        format!("{}x", "<div>".repeat(13_000)),
        format!("<table><tr><td>\n{}x", "<b>".repeat(20_000)),
        format!("[{label}](u)"),
        format!("[![{label}](u)](v)"),
        // A plain image is drawn by our own view; one with a `]` in its words reaches the Kit.
        format!("![x [y] {short}](u)"),
        format!("![{short}][r]\n\n[r]: u"),
        format!("# [{short}](u)"),
        format!("a[^1]\n\n[^1]: [{short}](u)"),
        format!("| [{short}](u) |\n|---|"),
        // A `]` that closes nothing for the parser: in math, a code span, an escape, a tag or a destination.
        format!("[$]$ {short}](u)"),
        format!("![$]$ {short}](u)"),
        format!("[`]` {short}](u)"),
        format!("[\\] {short}](u)"),
        format!("[<a b=\"]\"></a> {short}](u)"),
        format!("[![a](<]>) {short}](u)"),
        // A span of math is read again as prose, where this is an image.
        format!("a $![x [y] {short}](u)$"),
        // Text the view writes out as it is and then reads as elements.
        format!("Result:\n\n<div><math><style>{}", "&lt;div&gt;".repeat(2000)),
        format!("<div><svg><script>{}</script></svg>", "&lt;div&gt;".repeat(2000)),
        // Ends the view leaves out when it writes the tree, which then reads back far deeper.
        format!("<div>{}</div>", "<span><li></li></span><span><dd></dd></span>".repeat(200)),
        // A code span until the line behind it makes a table of it.
        split_span(3000).concat(),
        // A block that goes on over empty lines, behind a byte order mark and behind a label that ends where none would.
        format!("\u{feff}<pre>{}", "\n\n<div>".repeat(2000)),
        format!("[^a\\]:b]: <pre>{}", "\n\n    <div>".repeat(2000)),
        format!("\u{feff}<pre>{}", "\n\n<span><li></li></span><span><dd></dd></span>".repeat(200)),
    ]
}

/// The most the counts pass without a read: drawn on 512 KiB of stack.
fn worst_passed() -> Vec<String> {
    let most = EMPHASIS / 2;
    vec![
        format!("[{}](u)", nested(most)),
        format!("[{}](u)", around("_a ", " a_", most)),
        format!("[{}](u)", around("~a ", " a~", most)),
        format!("[{}](u)", around("**a ", " a**", most / 2)),
        format!("![{}](u)", nested(most)),
        format!("- > - [{}](u)", nested(most)),
        // Tags in a line of text, which the view joins no deeper than it draws.
        format!("a {}", around("<b>", "</b>", 2000)),
        format!("a {}", around("<a href=u><q>", "</q></a>", 2000)),
        "<div align=center>\n\n".repeat(3000),
        // Behind the most quotes and lists the view draws as such.
        format!("{}[{}](u)", "> ".repeat(31), nested(most)),
        format!("{}[{}](u)", "- ".repeat(15), nested(most)),
    ]
}

/// The deepest HTML a block is passed with; the pieces of one tag, which are passed whatever they are; and raw text
/// among the tags of a line.
fn worst_html() -> Vec<String> {
    let mut texts = Vec::new();
    // Behind the most quotes and lists the view draws as such.
    for behind in ["".to_owned(), "> ".repeat(31), "- ".repeat(15)] {
        // Each of these tags can bring two elements the text does not name. One tag less where an element opens them.
        texts.push(format!("{behind}{}x", "<table><td>".repeat(TAGS / 2)));
        // The deepest that was found by trying many: a paragraph, a table and its parts for every two tags.
        texts.push(format!("{behind}{}", "<th a=1></p><table>".repeat(TAGS / 2)));
        texts.push(format!("{behind}<div>{}", "<span><li></li></span><span><dd></dd></span>".repeat((TAGS - 1) / 4)));
        texts.push(format!("{behind}<div>{}", "<sub><li></li></sub><q><li></li></q>".repeat((TAGS - 1) / 4)));
        texts.push(format!("{behind}<ul>{}", "<span><li></li></span>".repeat((TAGS - 1) / 2)));
        let open: String = (0..TAGS / 2).map(|at| format!("<b a={at}>")).collect();
        texts.push(format!("{behind}{open}{}x", "<p></b>".repeat(TAGS / 2)));
    }
    // One tag each, with text that would be elements if it were decoded and written as it is.
    let hidden = "&lt;div&gt;".repeat(3000);
    let alone = ["textarea", "title", "xmp", "noscript", "plaintext", "style", "script", "svg", "math", "iframe", "noembed", "noframes"];
    for name in alone.into_iter().chain(["template", "select", "T", "your-name"]) {
        texts.push(format!("<{name}>\n{hidden}"));
        texts.push(format!("a <{name}> {hidden}"));
    }
    // Raw text between tags of a line, inside the deepest marks and links that are passed.
    let line = format!("{}<T>&lt;div&gt;</T>", "<q><b>".repeat(15));
    texts.push(format!("[{}](u)", nested(EMPHASIS / 2).replace('x', &line)));
    texts
}

/// Lists nested by indentation alone, which no line says to the counts: at the deepest the view draws as lists, and as
/// deep as 64 KiB go.
fn indented() -> Vec<String> {
    let list = |deep: usize| (0..deep).map(|at| format!("{}- a\n", "  ".repeat(at))).collect::<String>();
    let most = (1..).take_while(|deep| list(*deep).len() <= 64 * 1024).last().unwrap_or(1);
    [15, 31, 32, 33, most].map(list).into()
}

/// Texts the parser of the bare Kit holds for more than half a minute in a debug build.
pub(crate) fn slow() -> Vec<String> {
    vec![format!("{}x", "2. ".repeat(10_900)), format!("{}x", "> ".repeat(32_000)), "[".repeat(64 * 1024), "[^a]: - - - ".repeat(2_700)]
}

/// The view alone, with no check before it.
struct Bare(SharedString);

impl Render for Bare {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = self.0.clone();
        let state = window.use_keyed_state("bare", cx, |_, cx| TextViewState::markdown(&text, cx));
        div().child(TextView::new(&state))
    }
}

/// A message, how often it was drawn, and whether it is whole.
struct Message(SharedString, usize, bool);

impl Render for Message {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.1 += 1;
        let copy = crate::CodeCopy {
            copied: std::sync::Arc::new(|_, _| false),
            copy: std::sync::Arc::new(|_, _, _| {}),
            group: "test".into(),
            hold: std::sync::Arc::new(|_| {}),
            owner: "test".into(),
            copied_label: "".into(),
        };
        let spec = self.2.then(|| std::sync::Arc::new(fugue_store::TranscriptRowSpec::default()));
        div().child(crate::markdown("message", self.0.clone(), spec, copy))
    }
}

/// What a message needs to be drawn, with no thread: a text that waits for one is drawn as written.
fn prepare(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    holding(cx);
}

#[gpui::test]
fn a_verdict_that_arrives_draws_the_message_again(cx: &mut TestAppContext) {
    prepare(cx);
    let (message, cx) = cx.add_window_view(|_, _| Message(generics().into(), 0, true));
    cx.run_until_parked();
    assert_eq!(asked(), 1);
    let before = message.read_with(cx, |message, _| message.1);
    answer_one(cx);
    assert!(message.read_with(cx, |message, _| message.1) > before);
}

/// More small doubtful parts than the reader keeps answers, before one that is read behind.
#[gpui::test]
fn a_message_of_many_doubtful_parts_settles(cx: &mut TestAppContext) {
    prepare(cx);
    let small: String = (0..64).map(|at| format!("{at} <br> <math>\n\n```\nx\n```\n\n")).collect();
    PARSES.set(0);
    let (message, cx) = cx.add_window_view(|_, _| Message(format!("{small}{}", generics()).into(), 0, true));
    cx.run_until_parked();
    assert_eq!(asked(), 1, "the large one");
    assert!(PARSES.get() >= 64, "the small ones are read where they are drawn");
    answer_one(cx);
    assert_eq!(asked(), 0, "nothing is asked for again");
    let (reads, draws) = (PARSES.get(), message.read_with(cx, |message, _| message.1));
    cx.run_until_parked();
    assert_eq!(message.read_with(cx, |message, _| message.1), draws, "no further frame is asked for");
    message.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!((PARSES.get(), asked()), (reads, 0), "a later frame reads nothing");
    message.update(cx, |message, cx| {
        message.0 = "0 <br> <math> and more".into();
        cx.notify();
    });
    cx.run_until_parked();
    assert!(PARSES.get() > reads, "a part of another text is read, whatever was said of the one at its place");
}

#[gpui::test]
#[ignore = "the child process of the test below: without the gate it dies"]
fn draw_in_child(cx: &mut TestAppContext) {
    let Some(at) = std::env::var(CHILD).ok() else { return };
    if at == WALK {
        return walk(cx);
    }
    let parse_only = at.strip_prefix(PARSE);
    let Ok(at) = parse_only.unwrap_or(&at).parse::<usize>() else { return };
    let hostile = overflowing().len();
    let Some(text) = overflowing().into_iter().chain(worst_passed()).chain(worst_html()).chain(indented()).nth(at) else { return };
    prepare(cx);
    // What the Kit does off the thread that draws.
    if parse_only.is_some() {
        let state = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&text, cx)));
        cx.run_until_parked();
        std::mem::forget(state);
        return;
    }
    // What is passed is drawn by the view as it is, a hostile text as a message.
    let (_, cx) = if at < hostile {
        let (_, cx) = cx.add_window_view(|_, _| Message(text.into(), 0, true));
        ((), cx)
    } else {
        let (_, cx) = cx.add_window_view(|_, _| Bare(text.into()));
        ((), cx)
    };
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// Messages the view would overflow on, or hold a verdict it must not, if one of them were drawn before it is whole:
/// a span that a later line splits, and HTML behind a fence.
fn walked() -> Vec<String> {
    let entities = "&lt;div&gt;".repeat(2000);
    let html = [
        format!("<div><math><style>{entities}"),
        format!("<div>{}", "<span><li></li></span><span><dd></dd></span>".repeat(200)),
        format!("\u{feff}<pre>{}", "\n\n<div>".repeat(2000)),
    ];
    let behind_a_fence = html.map(|html| format!("```\n<b>\n```\n{html}"));
    [split_span(3000).concat()].into_iter().chain(behind_a_fence).collect()
}

/// The lengths of `text` it is drawn at: those around its start, its end and the first and last lines and code marks,
/// where what it means changes, and every 400th between.
fn steps(text: &str) -> Vec<usize> {
    let ends = |mark: char| {
        let found: Vec<usize> = text.match_indices(mark).map(|(at, _)| at).collect();
        let last = found.len().saturating_sub(4);
        found.iter().take(4).chain(found.iter().skip(last)).copied().collect::<Vec<_>>()
    };
    let marks: Vec<usize> = [vec![0, text.len()], ends('\n'), ends('`')].concat();
    let near = |end: usize| end.is_multiple_of(400) || marks.iter().any(|&mark| end.abs_diff(mark) <= 6);
    (1..=text.len()).filter(|&end| near(end) && text.is_char_boundary(end)).collect()
}

/// Draws each of `walked` as it grows. Nothing of a message is read while it does.
fn walk(cx: &mut TestAppContext) {
    prepare(cx);
    for text in walked() {
        // Each is one the view may not be given as it is, however the draws below go.
        assert_ne!(counted(&text), Some(true), "{text:.40}");
        let (message, cx) = cx.add_window_view(|_, _| Message("".into(), 0, false));
        PARSES.set(0);
        for end in steps(&text) {
            message.update(cx, |message, cx| {
                message.0 = text.get(..end).unwrap_or_default().to_owned().into();
                cx.notify();
            });
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
        assert_eq!((PARSES.get(), asked()), (0, 0), "{text:.40}");
    }
}

/// Draws the text `at` names in a process of its own, with `stack` bytes for its thread when that is given.
fn drawn_alone(at: impl std::fmt::Display, stack: Option<usize>) {
    let Ok(this) = std::env::current_exe() else { panic!("no test binary") };
    let mut child = Command::new(this);
    child.args(["--exact", "gate_draw_tests::draw_in_child", "--ignored"]).env(CHILD, at.to_string());
    if let Some(stack) = stack {
        child.env("RUST_MIN_STACK", stack.to_string());
    }
    let Ok(child) = child.output() else { panic!("no child process") };
    assert!(child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"), "{at}: {}", child.status);
}

#[test]
fn a_hostile_message_is_drawn() {
    (0..overflowing().len()).for_each(|at| drawn_alone(at, None));
}

/// Draws each of `texts`, which are numbered from `first`, on a thread of `stack` bytes.
fn drawn_each(texts: &[String], first: usize, stack: usize) {
    for (at, text) in texts.iter().enumerate() {
        let known = depth::marks(text) > EMPHASIS || counted(text) == Some(true);
        assert!(known || depth::drawable(text), "{at}: {text:.80}");
        drawn_alone(first + at, Some(stack));
    }
}

#[test]
fn what_is_passed_is_drawn_on_the_smallest_stack() {
    drawn_each(&worst_passed(), overflowing().len(), 512 * 1024);
}

/// The Kit draws on the main thread, of 8 MiB, and parses on one of 512 KiB or more. A debug build holds these tags on
/// the smallest only where no quote or list is before them; a release build holds three times as many behind the most.
#[test]
fn the_most_html_that_is_passed_is_parsed_and_drawn() {
    let (texts, first) = (worst_html(), overflowing().len() + worst_passed().len());
    drawn_each(&texts, first, 8 << 20);
    for (at, text) in texts.iter().enumerate().filter(|(_, text)| text.starts_with('<')) {
        assert!(tags(text) <= TAGS, "{at}");
        drawn_alone(format!("{PARSE}{}", first + at), Some(512 * 1024));
    }
}

#[test]
fn a_list_nested_by_indentation_is_parsed_and_drawn() {
    let (texts, first) = (indented(), overflowing().len() + worst_passed().len() + worst_html().len());
    drawn_each(&texts, first, 8 << 20);
    for at in 0..texts.len() {
        drawn_alone(format!("{PARSE}{}", first + at), Some(512 * 1024));
    }
}

/// On the 512 KiB of the smallest thread. A debug build needs more than that to draw even a short text as written
/// behind a fence, so it has four times as much.
#[test]
fn a_message_that_grows_is_drawn_as_it_grows() {
    drawn_alone(WALK, Some(if cfg!(debug_assertions) { 2 << 20 } else { 512 << 10 }));
}

//! The hostile texts of a message, drawn each in a process of its own: a draw that overflows ends that process only.

use std::process::Command;

use gpui::{div, prelude::*, Context, Render, SharedString, TestAppContext, Window};
use gpui_component::text::{TextView, TextViewState};

use crate::depth::{self, counted, EMPHASIS};
use crate::gate_tests::generics;
use crate::linking::tests::{answer_one, asked, holding};

/// Set for the child process: which text it draws.
const CHILD: &str = "FUGUE_DRAW_MESSAGE";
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
    ]
}

/// The most the counts pass without a read, and the most a verdict is stretched to: drawn on 512 KiB of stack.
fn worst_passed() -> Vec<String> {
    let most = EMPHASIS / 2;
    let stretched = most + EMPHASIS / 8;
    vec![
        format!("[{}](u)", nested(most)),
        format!("[{}](u)", around("_a ", " a_", most)),
        format!("[{}](u)", around("~a ", " a~", most)),
        format!("[{}](u)", around("**a ", " a**", most / 2)),
        format!("![{}](u)", nested(most)),
        format!("- > - [{}](u)", nested(most)),
        format!("[{}](u)", nested(stretched)),
    ]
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

/// A message, and how often it was drawn.
struct Message(SharedString, usize);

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
        div().child(crate::markdown("message", self.0.clone(), None, copy))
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
    let (message, cx) = cx.add_window_view(|_, _| Message(generics().into(), 0));
    cx.run_until_parked();
    assert_eq!(asked(), 1);
    let before = message.read_with(cx, |message, _| message.1);
    answer_one(cx);
    assert!(message.read_with(cx, |message, _| message.1) > before);
}

#[gpui::test]
#[ignore = "the child process of the test below: without the gate it dies"]
fn draw_in_child(cx: &mut TestAppContext) {
    let Some(at) = std::env::var(CHILD).ok().and_then(|at| at.parse::<usize>().ok()) else { return };
    let hostile = overflowing().len();
    let Some(text) = overflowing().into_iter().chain(worst_passed()).nth(at) else { return };
    prepare(cx);
    // What is passed is drawn by the view as it is, a hostile text as a message.
    let (_, cx) = if at < hostile {
        let (_, cx) = cx.add_window_view(|_, _| Message(text.into(), 0));
        ((), cx)
    } else {
        let (_, cx) = cx.add_window_view(|_, _| Bare(text.into()));
        ((), cx)
    };
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// Draws text number `at` in a process of its own, with `stack` bytes for its thread when that is given.
fn drawn_alone(at: usize, stack: Option<usize>) {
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

#[test]
fn what_is_passed_is_drawn_on_the_smallest_stack() {
    for (at, text) in worst_passed().iter().enumerate() {
        assert!(depth::marks(text) > EMPHASIS || counted(text) == Some(true), "{at}");
        drawn_alone(overflowing().len() + at, Some(512 * 1024));
    }
}

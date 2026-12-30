use std::process::Command;

use gpui::{div, prelude::*, Context, ElementId, Entity, Render, SharedString, TestAppContext, Window};

use crate::depth::{counted, PARSES};
use crate::judged::{self, Judged};
use crate::linking::tests::{answer_one, asked, holding};
use crate::parts::View;

/// Set for the child process: which text it draws.
const CHILD: &str = "FUGUE_DRAW_MESSAGE";
const WRITTEN: &str = "shown as written";

fn around(open: &str, close: &str, deep: usize) -> String {
    format!("{}x{}", open.repeat(deep), close.repeat(deep))
}

/// Texts whose draw overflows the stack of the bare Kit 1.2.0.
fn overflowing() -> Vec<String> {
    let label = around("*a ", " a*", 5000);
    vec![
        around("<div>", "</div>", 2400),
        around("<ul><li>", "</li></ul>", 600),
        format!("<div>\n{}", "<span><div></span>".repeat(600)),
        "<div></x>".repeat(2400),
        format!("<pre>\n\n{}", "<span>\n\n".repeat(600)),
        "<div =\">".repeat(600),
        "<!-- a --!><span>".repeat(600),
        format!("[{label}](u)"),
        format!("[![{label}](u)](v)"),
        format!("<div>\n{}x", "<div>".repeat(13_000)),
        format!("{}x", "<div>".repeat(13_000)),
        format!("<table><tr><td>\n{}x", "<b>".repeat(20_000)),
    ]
}

/// Texts the parser of the bare Kit holds for more than half a minute in a debug build.
fn slow() -> Vec<String> {
    vec![format!("{}x", "2. ".repeat(10_900)), format!("{}x", "> ".repeat(32_000)), "[".repeat(64 * 1024), "[^a]: - - - ".repeat(2_700)]
}

fn drawn(parts: Option<Vec<View>>, source: &str) -> String {
    match parts {
        None => source.to_owned(),
        Some(parts) => parts.iter().filter_map(View::text).map(SharedString::to_string).collect(),
    }
}

/// One row, as `MdBlocks` draws it, with a state of its own that stands for it while it is shown.
#[derive(Default)]
struct Row(Judged, Option<Entity<()>>);

impl Row {
    fn shown(&mut self, raw: &str, text: &str, settled: bool, cx: &mut TestAppContext) -> String {
        let (raw, source) = (SharedString::from(raw.to_owned()), SharedString::from(text.to_owned()));
        let state = self.1.get_or_insert_with(|| cx.update(|cx| cx.new(|_| ()))).downgrade();
        let id = ElementId::from("row");
        let parts = cx.update(|cx| self.0.parts(&judged::Row { id: &id, holder: state.into() }, &raw, &source, settled, cx));
        drawn(parts, text)
    }

    /// A message that is still growing.
    fn growing(&mut self, text: &str, cx: &mut TestAppContext) -> String {
        self.shown(text, text, false, cx)
    }
}

/// What a whole message comes to when every read it asks for is done.
fn refused(text: &str, cx: &mut TestAppContext) -> bool {
    let mut row = Row::default();
    let mut shown = row.shown(text, text, true, cx);
    while row.0.waiting {
        answer_one(cx);
        shown = row.shown(text, text, true, cx);
    }
    shown.contains(WRITTEN)
}

/// Some 3 KiB that the counts cannot pass, too much to read where it is drawn.
fn generics() -> String {
    format!("{}\n", "- a `Vec<T>` of the list\n".repeat(120))
}

#[gpui::test]
fn a_hostile_message_is_shown_as_written(cx: &mut TestAppContext) {
    holding(cx);
    for (at, text) in overflowing().iter().enumerate() {
        assert!(refused(text, cx), "overflowing {at}");
    }
    PARSES.set(0);
    for (at, text) in slow().iter().enumerate() {
        assert!(refused(text, cx), "slow {at}");
    }
    assert_eq!((PARSES.get(), asked()), (0, 0), "a slow text is refused by the counts alone");
}

#[gpui::test]
fn an_ordinary_answer_is_not_read_to_be_judged(cx: &mut TestAppContext) {
    holding(cx);
    let block = "## A `Vec<T>` of *one* [file](a.rs) or **two**\r\n\r\n- [x] the_long_name_of_it <br>\r\n- a * b\r\n\r\n";
    let answer = format!("{}```rust\nfn f(v: Vec<u8>) {{ a[0] = [1]; }}\n```\n", block.repeat(300));
    PARSES.set(0);
    let shown = Row::default().growing(&answer, cx);
    assert!(!shown.contains(WRITTEN));
    // Only the split at the fence: no part of it is asked about.
    assert_eq!((PARSES.get(), asked()), (0, 0));
    assert_eq!(counted(block), Some(true));
    // Emphasis counts inside brackets only, so a long list of bold links is ordinary.
    assert_eq!(counted(&"- [**name**](a.rs): **what** it does\n".repeat(400)), Some(true));
    let bold = "**a** ".repeat(250);
    assert_eq!(counted(&format!("[{bold}](u)")), Some(false));
    // A `]` in a code span, an escape or a tag closes nothing, and neither does the end of a line.
    for hidden in ["`]`", "\\]", "<a b=\"]\">"] {
        let half = "**a** ".repeat(120);
        assert_eq!(counted(&format!("[{half}{hidden}\r\n{half}](u)")), Some(false), "{hidden}");
    }
    let half = "**a** ".repeat(150);
    assert_eq!(counted(&format!("[x {half}\n\n[y {half}")), Some(true), "an empty line ends a block");
}

#[gpui::test]
fn a_small_doubtful_text_is_read_at_once_and_once(cx: &mut TestAppContext) {
    holding(cx);
    let text = "- a `Vec<T>`".repeat(40);
    assert_eq!(counted(&text), None);
    let mut row = Row::default();
    PARSES.set(0);
    assert!(!row.growing(&text, cx).contains(WRITTEN));
    let read = PARSES.get();
    assert!(read > 0);
    assert!(!row.growing(&text, cx).contains(WRITTEN));
    assert_eq!((PARSES.get(), asked()), (read, 0), "the same text is not read again");
}

#[gpui::test]
fn a_larger_doubtful_text_is_written_until_it_is_read_behind(cx: &mut TestAppContext) {
    holding(cx);
    let (text, mut row) = (generics(), Row::default());
    PARSES.set(0);
    assert!(row.shown(&text, &text, true, cx).contains(WRITTEN));
    assert!(row.shown(&text, &text, true, cx).contains(WRITTEN));
    assert_eq!((PARSES.get(), asked()), (0, 1), "not read here, and asked once");
    assert!(row.0.waiting);
    answer_one(cx);
    assert!(!row.shown(&text, &text, true, cx).contains(WRITTEN));
    assert!(!row.0.waiting);
}

#[gpui::test]
fn a_text_that_grows_keeps_its_verdict_while_it_is_read(cx: &mut TestAppContext) {
    holding(cx);
    let (mut text, mut row) = (generics(), Row::default());
    row.growing(&text, cx);
    answer_one(cx);
    assert!(!row.growing(&text, cx).contains(WRITTEN));
    for _ in 0..3 {
        text.push_str("- one more `Vec<T>`\n");
        assert!(!row.growing(&text, cx).contains(WRITTEN), "no flicker");
    }
    // The first of them is read; the row has grown past the next before it was.
    answer_one(cx);
    assert!(!row.growing(&text, cx).contains(WRITTEN));
    // Only its links changed: what was said of it stands.
    let links = text.replacen("`Vec<T>`", "[`Vec<T>`](x:0)", 1);
    assert!(!row.shown(&text, &links, true, cx).contains(WRITTEN));
    // Much new HTML is not drawn on an old word.
    let deep = format!("{text}{}", "<div>".repeat(20));
    assert_eq!(counted(&deep), None);
    assert!(row.growing(&deep, cx).contains(WRITTEN));
}

#[gpui::test]
fn a_text_the_counts_refuse_is_written_whatever_was_said_before(cx: &mut TestAppContext) {
    holding(cx);
    let (mut text, mut row) = (generics(), Row::default());
    row.growing(&text, cx);
    answer_one(cx);
    row.growing(&text, cx);
    text.push_str(&format!("{}x", "> ".repeat(200)));
    assert!(row.growing(&text, cx).contains(WRITTEN));
}

#[gpui::test]
fn a_verdict_read_late_is_taken_by_the_row_that_has_grown(cx: &mut TestAppContext) {
    holding(cx);
    let (mut text, mut row) = (generics(), Row::default());
    assert!(row.growing(&text, cx).contains(WRITTEN));
    text.push_str("- more\n");
    assert!(row.growing(&text, cx).contains(WRITTEN));
    answer_one(cx);
    assert!(!row.growing(&text, cx).contains(WRITTEN), "from the text it grew from");
}

#[gpui::test]
fn a_refused_text_is_asked_again_only_when_it_is_whole(cx: &mut TestAppContext) {
    holding(cx);
    let mut text = around("<div>", "</div>", 40);
    let mut row = Row::default();
    assert!(row.growing(&text, cx).contains(WRITTEN));
    PARSES.set(0);
    for _ in 0..3 {
        text.push_str(" more");
        assert!(row.growing(&text, cx).contains(WRITTEN));
    }
    assert_eq!((PARSES.get(), asked()), (0, 0));
    assert!(row.shown(&text, &text, true, cx).contains(WRITTEN));
    assert!(PARSES.get() > 0, "the whole text is read");
}

#[gpui::test]
fn a_text_queued_for_a_row_that_is_gone_is_not_read(cx: &mut TestAppContext) {
    holding(cx);
    // Both readers are taken.
    let mut busy = [Row::default(), Row::default()];
    for (row, words) in busy.iter_mut().zip(["x\n", "y\n"]) {
        row.growing(&format!("{words}{}", generics()), cx);
    }
    let text = generics();
    let mut gone = Row::default();
    gone.shown("z", &text, false, cx);
    assert_eq!(asked(), 2);
    drop(gone);
    cx.update(|_| {});
    answer_one(cx);
    assert_eq!(asked(), 1, "nothing is read for it");
}

#[gpui::test]
fn a_bare_return_does_not_hide_a_text_in_a_fence(cx: &mut TestAppContext) {
    holding(cx);
    assert!(refused(&format!("```\r```\r\r{}", around("<div>", "</div>", 2400)), cx));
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
    let Some(text) = overflowing().into_iter().nth(at) else { return };
    prepare(cx);
    let (_, cx) = cx.add_window_view(|_, _| Message(text.into(), 0));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

#[test]
fn a_hostile_message_is_drawn() {
    let Ok(this) = std::env::current_exe() else { panic!("no test binary") };
    for at in 0..overflowing().len() {
        let mut child = Command::new(&this);
        child.args(["--exact", "gate_tests::draw_in_child", "--ignored"]).env(CHILD, at.to_string());
        let Ok(child) = child.output() else { panic!("no child process") };
        assert!(child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"), "{at}: {}", child.status);
    }
}

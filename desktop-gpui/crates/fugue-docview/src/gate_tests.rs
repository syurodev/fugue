use std::process::Command;

use gpui::{div, prelude::*, Context, Render, SharedString, TestAppContext, Window};

use crate::depth::{counted, PARSES};
use crate::parts::{of_message, Judged, View};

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

fn shown(text: &str, judged: &mut Judged) -> String {
    let source = SharedString::from(text.to_owned());
    match of_message(&source, judged) {
        None => source.to_string(),
        Some(parts) => parts.iter().filter_map(View::text).map(SharedString::to_string).collect(),
    }
}

fn refused(text: &str) -> bool {
    shown(text, &mut Judged::default()).contains(WRITTEN)
}

#[test]
fn a_hostile_message_is_shown_as_written() {
    for (at, text) in overflowing().iter().enumerate() {
        assert!(refused(text), "overflowing {at}");
    }
    PARSES.set(0);
    for (at, text) in slow().iter().enumerate() {
        assert!(refused(text), "slow {at}");
    }
    assert_eq!(PARSES.get(), 0, "a slow text is refused by the counts alone");
}

#[test]
fn an_ordinary_answer_is_not_read_to_be_judged() {
    let block = "## A `Vec<T>` of *one* [file](a.rs) or **two**\r\n\r\n- [x] the_long_name_of_it <br>\r\n- a * b\r\n\r\n";
    let answer = format!("{}```rust\nfn f(v: Vec<u8>) {{ a[0] = [1]; }}\n```\n", block.repeat(300));
    PARSES.set(0);
    let shown = shown(&answer, &mut Judged::default());
    assert!(!shown.contains(WRITTEN));
    // Only the split at the fence: no part of it is asked about.
    assert_eq!(PARSES.get(), 0);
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

#[test]
fn a_text_the_counts_cannot_pass_is_read_once() {
    let generics = format!("{}\n", "- a `Vec<T>`".repeat(40));
    assert_eq!(counted(&generics), None);
    let mut judged = Judged::default();
    PARSES.set(0);
    assert!(!shown(&generics, &mut judged).contains(WRITTEN));
    let read = PARSES.get();
    assert!(read > 0);
    assert!(!shown(&generics, &mut judged).contains(WRITTEN));
    assert_eq!(PARSES.get(), read, "the same text is not read again");
}

#[test]
fn a_refused_text_that_grows_is_not_read_again() {
    let mut judged = Judged::default();
    let mut text = around("<div>", "</div>", 40);
    assert!(shown(&text, &mut judged).contains(WRITTEN));
    PARSES.set(0);
    for _ in 0..3 {
        text.push_str(" more");
        assert!(shown(&text, &mut judged).contains(WRITTEN));
    }
    assert_eq!(PARSES.get(), 0);
}

#[test]
fn a_bare_return_does_not_hide_a_text_in_a_fence() {
    assert!(refused(&format!("```\r```\r\r{}", around("<div>", "</div>", 2400))));
}

struct Message(SharedString);

impl Render for Message {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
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

#[gpui::test]
#[ignore = "the child process of the test below: without the gate it dies"]
fn draw_in_child(cx: &mut TestAppContext) {
    let Some(at) = std::env::var(CHILD).ok().and_then(|at| at.parse::<usize>().ok()) else { return };
    let Some(text) = overflowing().into_iter().nth(at) else { return };
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let (_, cx) = cx.add_window_view(|_, _| Message(text.into()));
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

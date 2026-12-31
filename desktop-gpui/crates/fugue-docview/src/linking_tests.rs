use std::cell::RefCell;

use gpui::prelude::*;
use gpui::{div, TestAppContext, Window};

use super::*;
use crate::code_copy::CodeCopy;
use crate::depth::PARSES;

#[path = "linking_bounds_tests.rs"]
mod bounds;

type Read = (crate::answer::Answer<Option<String>>, Arc<Job>);

thread_local!(static ASKED: RefCell<Vec<Read>> = const { RefCell::new(Vec::new()) });

/// A reader that answers only when the test says so.
fn held(job: Arc<Job>) -> Answered<Option<String>> {
    let (answer, answered) = answer();
    ASKED.with_borrow_mut(|asked| asked.push((answer, job)));
    answered
}

pub(crate) fn asked() -> usize {
    ASKED.with_borrow(Vec::len)
}

/// The thread's work on the oldest read asked for.
pub(crate) fn answer_one(cx: &mut TestAppContext) {
    let (answer, job) = ASKED.with_borrow_mut(|asked| asked.remove(0));
    // On a thread as in the client: the room a test has is too small for what is read there.
    answer.send(block_on(on_a_thread(job)).flatten());
    cx.run_until_parked();
}

pub(crate) fn holding(cx: &mut TestAppContext) {
    cx.update(|cx| linker(cx).update(cx, |linker, _| linker.read = held));
}

/// A message that names `a.rs` in its first line, `words` long.
fn message(words: &str) -> (SharedString, Arc<TranscriptRowSpec>) {
    let source = format!("See `a.rs`.\n\n{words}");
    let file = TranscriptFileRefAnnotation {
        kind: "code".into(),
        start: 5,
        end: 9,
        text: "a.rs".into(),
        path: "a.rs".into(),
        ..Default::default()
    };
    let notes = fugue_store::TranscriptTextAnnotations { file_refs: vec![file], ..Default::default() };
    (source.into(), Arc::new(TranscriptRowSpec { annotations: Some(notes), ..Default::default() }))
}

/// An ordinary answer of some 20 KiB.
fn answer_of_20k() -> String {
    "Some words of the answer, one line of it.\n\n".repeat(480)
}

fn kept(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| linker(cx).read(cx).kept.len())
}

fn row(cx: &mut TestAppContext) -> Entity<Linked> {
    cx.update(|cx| cx.new(|_| Linked::default()))
}

fn refresh(row: &Entity<Linked>, id: &str, message: &(SharedString, Arc<TranscriptRowSpec>), cx: &mut TestAppContext) -> String {
    let id = ElementId::from(SharedString::from(id.to_owned()));
    row.update(cx, |row, cx| {
        row.refresh(&id, &message.0, &message.1, cx);
        row.text.to_string()
    })
}

fn linked(text: &str) -> bool {
    text.contains("[`a.rs`](fugue-file-")
}

#[gpui::test]
fn a_long_answer_is_read_behind_and_has_its_links_after(cx: &mut TestAppContext) {
    holding(cx);
    let (long, one) = (message(&answer_of_20k()), row(cx));
    PARSES.set(0);
    assert_eq!(refresh(&one, "r", &long, cx), long.0.as_ref(), "plain until it is read");
    assert_eq!(refresh(&one, "r", &long, cx), long.0.as_ref());
    assert_eq!((PARSES.get(), asked()), (0, 1), "not read here, and asked once");
    answer_one(cx);
    assert!(linked(&refresh(&one, "r", &long, cx)));
    // Another row with the same text, or this one when it comes back, has it at once.
    assert!(linked(&refresh(&row(cx), "other", &long, cx)));
    assert_eq!(asked(), 0);
}

#[gpui::test]
fn a_small_text_is_read_at_once(cx: &mut TestAppContext) {
    holding(cx);
    let (short, one) = (message("Done."), row(cx));
    assert!(linked(&refresh(&one, "r", &short, cx)));
    assert_eq!(asked(), 0);
}

#[gpui::test]
fn a_text_that_takes_too_long_stays_plain_and_leaves_the_ui_free(cx: &mut TestAppContext) {
    holding(cx);
    let (hostile, one) = (message(&"a\n".repeat(20_000)), row(cx));
    PARSES.set(0);
    assert_eq!(refresh(&one, "r", &hostile, cx), hostile.0.as_ref());
    cx.executor().advance_clock(LIMIT);
    cx.run_until_parked();
    assert_eq!(refresh(&one, "r", &hostile, cx), hostile.0.as_ref());
    assert_eq!(PARSES.get(), 0);
    one.read_with(cx, |row, _| assert!(!row.waiting, "it is not waited for any more"));
    // Its thread still counts: one more may start beside it, not two.
    let shown = [row(cx), row(cx)];
    for (one, words) in shown.iter().zip(["b\n", "c\n"]) {
        refresh(one, words, &message(&words.repeat(2000)), cx);
    }
    assert_eq!(asked(), 2);
    answer_one(cx);
    assert_eq!(asked(), 2, "the next one starts when it ends");
    assert_eq!(refresh(&one, "r", &hostile, cx), hostile.0.as_ref(), "a late answer does not change what was said");
}

#[gpui::test]
fn a_row_waits_for_its_newest_text_only_and_a_late_answer_is_not_put_on_it(cx: &mut TestAppContext) {
    holding(cx);
    // Both readers are busy with other rows.
    for words in ["x", "y"] {
        refresh(&row(cx), words, &message(&format!("{words} {}", answer_of_20k())), cx);
    }
    let one = row(cx);
    let (first, second) = (message(&format!("first {}", answer_of_20k())), message(&format!("second {}", answer_of_20k())));
    refresh(&one, "r", &first, cx);
    refresh(&one, "r", &second, cx);
    let waiting = cx.update(|cx| linker(cx).read(cx).waiting.len());
    assert_eq!(waiting, 1, "the newest only");
    answer_one(cx);
    assert_eq!(refresh(&one, "r", &second, cx), second.0.as_ref(), "another text's answer");
    answer_one(cx);
    answer_one(cx);
    assert!(refresh(&one, "r", &second, cx).contains("second"));
    assert!(linked(&refresh(&one, "r", &second, cx)));
}

#[gpui::test]
fn a_grown_text_keeps_the_links_it_had_while_it_is_read(cx: &mut TestAppContext) {
    holding(cx);
    let one = row(cx);
    let start = message(&answer_of_20k());
    refresh(&one, "r", &start, cx);
    answer_one(cx);
    let read = refresh(&one, "r", &start, cx);
    let grown = message(&format!("{}And more.", answer_of_20k()));
    assert_eq!(refresh(&one, "r", &grown, cx), format!("{read}And more."));
    // A text that changed above keeps nothing.
    let changed = message(&format!("Other. {}", answer_of_20k()));
    assert_eq!(refresh(&one, "r", &changed, cx), changed.0.as_ref());
}

#[gpui::test]
fn a_lock_drops_every_text_and_what_was_being_read(cx: &mut TestAppContext) {
    holding(cx);
    let one = row(cx);
    refresh(&one, "small", &message("Done."), cx);
    let long = message(&answer_of_20k());
    refresh(&row(cx), "r", &long, cx);
    assert_eq!(kept(cx), 1);
    cx.update(forget_linked);
    assert_eq!(kept(cx), 0);
    answer_one(cx);
    assert_eq!(kept(cx), 0, "asked before the lock");
}

#[test]
fn a_thread_reads_what_the_row_would() {
    let (source, spec) = message("Done.");
    let listed = file_refs::listed(&spec).map(<[_]>::to_vec);
    let out = block_on(on_a_thread(Arc::new(Job { source, listed })));
    assert!(out.flatten().is_some_and(|out| linked(&out)));
}

fn block_on<T>(answered: Answered<T>) -> Option<T> {
    loop {
        if let Some(value) = answered.taken() {
            return value;
        }
        std::thread::yield_now();
    }
}

struct Host {
    draws: usize,
    message: (SharedString, Arc<TranscriptRowSpec>),
}

impl gpui::Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.draws += 1;
        let copy = CodeCopy {
            copied: Arc::new(|_, _| false),
            copy: Arc::new(|_, _, _| {}),
            group: "g".into(),
            hold: Arc::new(|_| {}),
            owner: "m".into(),
            copied_label: "".into(),
        };
        let view =
            crate::md_blocks::markdown("m", self.message.0.clone(), Some(self.message.1.clone()), copy).with_files(Arc::new(|_, _| {}));
        div().w_full().flex().flex_col().child(div().w_full().debug_selector(|| "message".into()).child(view))
    }
}

#[gpui::test]
fn a_message_does_not_move_when_its_spans_become_links(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    holding(cx);
    // Spans in lines that wrap, where a wider link would break them another way.
    let message = message(&"Look at `a.rs` and at the rest of the line, which goes on until it wraps. ".repeat(40));
    let (host, cx) = cx.add_window_view(|_, _| Host { draws: 0, message });
    cx.run_until_parked();
    let before = cx.debug_bounds("message");
    assert_eq!(asked(), 1);
    let drawn = host.read_with(cx, |host, _| host.draws);
    let (answer, job) = ASKED.with_borrow_mut(|asked| asked.remove(0));
    answer.send(job.read());
    cx.run_until_parked();
    assert!(host.read_with(cx, |host, _| host.draws) > drawn, "the answer draws the row again, with its links");
    assert_eq!(cx.debug_bounds("message"), before);
}

//! What bounds the reading of a long message: whose turn it is, what is kept, and what a grown text may not do.

use gpui::{div, TestAppContext, Window};

use super::*;

/// Both readers are taken by rows of their own.
fn busy(cx: &mut TestAppContext) -> [Entity<Linked>; 2] {
    let rows = [row(cx), row(cx)];
    for (one, words) in rows.iter().zip(["x", "y"]) {
        refresh(one, words, &message(&format!("{words} {}", answer_of_20k())), cx);
    }
    rows
}

fn waiting(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| linker(cx).read(cx).waiting.len())
}

#[gpui::test]
fn a_lock_drops_what_waits_for_a_reader(cx: &mut TestAppContext) {
    holding(cx);
    let _busy = busy(cx);
    let one = row(cx);
    refresh(&one, "r", &message(&answer_of_20k()), cx);
    assert_eq!(waiting(cx), 1);
    cx.update(forget_linked);
    assert_eq!(waiting(cx), 0);
    answer_one(cx);
    assert_eq!(asked(), 1, "nothing is read after the lock");
}

#[gpui::test]
fn a_row_that_asks_again_keeps_its_turn(cx: &mut TestAppContext) {
    holding(cx);
    let _busy = busy(cx);
    let (first, second) = (row(cx), row(cx));
    let (a, b) = (message(&format!("a {}", answer_of_20k())), message(&format!("b {}", answer_of_20k())));
    refresh(&first, "a", &a, cx);
    refresh(&second, "b", &b, cx);
    refresh(&first, "a", &a, cx);
    answer_one(cx);
    let next = ASKED.with_borrow(|asked| asked.last().map(|(_, job)| job.source.clone()));
    assert_eq!(next, Some(a.0));
}

#[gpui::test]
fn a_text_queued_for_a_row_that_is_gone_is_not_read(cx: &mut TestAppContext) {
    holding(cx);
    let _busy = busy(cx);
    let one = row(cx);
    refresh(&one, "r", &message(&answer_of_20k()), cx);
    drop(one);
    cx.update(|_| {});
    answer_one(cx);
    assert_eq!((asked(), waiting(cx)), (1, 0));
}

#[gpui::test]
fn link_numbers_of_another_list_of_files_are_not_kept(cx: &mut TestAppContext) {
    holding(cx);
    let one = row(cx);
    let start = message(&answer_of_20k());
    refresh(&one, "r", &start, cx);
    answer_one(cx);
    assert!(linked(&refresh(&one, "r", &start, cx)));
    let (source, spec) = message(&format!("{}And more.", answer_of_20k()));
    let mut spec = (*spec).clone();
    if let Some(file) = spec.annotations.as_mut().and_then(|notes| notes.file_refs.first_mut()) {
        file.path = "b.rs".into();
    }
    let grown = (source, Arc::new(spec));
    assert_eq!(refresh(&one, "r", &grown, cx), grown.0.as_ref());
}

#[gpui::test]
fn a_message_past_the_longest_is_not_read(cx: &mut TestAppContext) {
    holding(cx);
    let one = row(cx);
    let long = message(&"a".repeat(LONGEST));
    assert_eq!(refresh(&one, "r", &long, cx), long.0.as_ref());
    assert_eq!(asked(), 0);
    refresh(&one, "r", &message(&"a".repeat(LONGEST - 100)), cx);
    assert_eq!(asked(), 1);
}

#[gpui::test]
fn what_is_kept_is_bounded_by_count_and_by_bytes(cx: &mut TestAppContext) {
    let keep = |count: usize, bytes: usize| {
        cx.update(|cx| {
            linker(cx).update(cx, |linker, _| {
                linker.kept.clear();
                for number in 0..count {
                    let source = format!("{number:08}{}", "x".repeat(bytes - 8)).into();
                    linker.keep(linker.locks, Arc::new(Job { source, listed: Some(Vec::new()) }), None);
                }
                linker.kept.len()
            })
        })
    };
    assert_eq!(keep(KEPT + 5, 8), KEPT);
    assert_eq!(keep(6, KEPT_BYTES / 4), 4);
}

#[test]
fn lines_ticks_and_marks_weigh_more_than_words() {
    assert!(small(&"a".repeat(INLINE)));
    assert!(!small(&"a\n".repeat(150)));
    assert!(!small(&"a~".repeat(150)));
    assert!(!small(&"`".repeat(500)));
}

#[gpui::test]
fn added_text_cannot_turn_a_link_into_text(cx: &mut TestAppContext) {
    holding(cx);
    let one = row(cx);
    let source = format!("See `a.rs`.\n\n{}``x `a.rs`", answer_of_20k());
    let at = source.len() as u32 - 5;
    let file = |start: u32| TranscriptFileRefAnnotation {
        kind: "code".into(),
        start,
        end: start + 4,
        text: "a.rs".into(),
        path: "a.rs".into(),
        ..Default::default()
    };
    let notes = fugue_store::TranscriptTextAnnotations { file_refs: vec![file(5), file(at)], ..Default::default() };
    let spec = Arc::new(TranscriptRowSpec { annotations: Some(notes), ..Default::default() });
    let start = (SharedString::from(source.clone()), spec.clone());
    refresh(&one, "r", &start, cx);
    answer_one(cx);
    assert!(refresh(&one, "r", &start, cx).ends_with(":1)"), "both are links");
    let grown = (SharedString::from(format!("{source} ``")), spec);
    let shown = refresh(&one, "r", &grown, cx);
    assert!(shown.ends_with("\n\n``x `a.rs` ``"), "the last block is as written");
    assert!(linked(&shown), "what is before it keeps its links");
}

#[test]
fn only_what_is_not_closed_can_take_in_what_follows() {
    for open in ["``x `a`", "a ` b", "\\` a `", "<b title=\"`\"", "| `a | b` |", "`a\nb`"] {
        assert!(may_take_in(open, " more"), "{open}");
    }
    assert!(may_take_in("`a`", "` more"));
    for closed in ["`a` and ``b`c``", "| `a` | `b` |", "`Vec<u8>` a < b", "```rust\nlet a = 1;\n```"] {
        assert!(!may_take_in(closed, " more"), "{closed}");
    }
    assert_eq!(last_block("a\n\nb\n \nc"), 7);
}

struct Gone {
    shown: bool,
    message: (SharedString, Arc<TranscriptRowSpec>),
}

impl gpui::Render for Gone {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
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
        div().w_full().when(self.shown, |el| el.child(view))
    }
}

#[gpui::test]
fn a_message_no_longer_drawn_gives_up_its_turn(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    holding(cx);
    let _busy = busy(cx);
    let message = message(&answer_of_20k());
    let (view, cx) = cx.add_window_view(|_, _| Gone { shown: true, message });
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| linker(cx).read(cx).waiting.len()), 1);
    view.update(cx, |view, cx| {
        view.shown = false;
        cx.notify();
    });
    for _ in 0..3 {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
    answer_one(cx);
    assert_eq!(asked(), 1, "only the other one is still being read");
}

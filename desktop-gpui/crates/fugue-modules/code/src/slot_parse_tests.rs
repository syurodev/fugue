use std::cell::RefCell;

use fugue_docview::{answer, Answer, Answered, Piece};

use super::*;
use crate::reading::LIMIT;

type Asked = Vec<Answer<Option<Vec<Piece>>>>;

thread_local!(static ASKED: RefCell<Asked> = RefCell::default());

/// A reader that answers when the test does.
fn held(_: std::sync::Arc<str>) -> Answered<Option<Vec<Piece>>> {
    let (sender, answered) = answer();
    ASKED.with_borrow_mut(|asked| asked.push(sender));
    answered
}

fn asked() -> usize {
    ASKED.with_borrow(Vec::len)
}

#[gpui::test]
fn one_document_is_read_at_a_time_and_one_too_slow_is_shown_as_source(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    bench.slot.update(bench.cx, |slot, _| slot.read_pieces = held);
    bench.open("w1", "a.md", None);
    bench.read("# A\n");
    bench.open("w1", "b.md", None);
    bench.read("# B\n");
    assert_eq!(asked(), 1, "the second waits");
    bench.cx.executor().advance_clock(LIMIT);
    bench.frames();
    assert_eq!(asked(), 1, "the thread past its limit is still the only one");
    bench.open("w1", "a.md", None);
    bench.read("# A\n");
    bench.slot.read_with(bench.cx, |slot, _| assert!(slot.unreadable().is_some() && slot.editor.is_some()));
    // It ends at last: the one that waits has its turn.
    drop(ASKED.with_borrow_mut(|asked| asked.remove(0)));
    bench.open("w1", "b.md", None);
    bench.read("# B\n");
    bench.frames();
    assert_eq!(asked(), 1);
    // A new text of the slow file is read again.
    bench.open("w1", "a.md", None);
    bench.read("# A, shorter\n");
    bench.slot.read_with(bench.cx, |slot, _| assert!(slot.unreadable().is_none()));
}

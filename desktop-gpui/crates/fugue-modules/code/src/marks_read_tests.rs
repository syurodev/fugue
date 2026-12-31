//! The marks as a file is read again, or is read empty (FUG-496).

use fugue_store::{FileBody, FileRead};
use gpui::TestAppContext;

use super::*;

#[gpui::test]
fn a_block_on_its_way_shut_is_gone_with_the_turn_it_was_of(cx: &mut TestAppContext) {
    let mut open = shown("a.rs", cx);
    for (turn, still_there) in [("turn", true), ("next", false)] {
        open.removed();
        open.press_red_line();
        assert!(open.cx.debug_bounds("old-block").is_some());
        let read = open.read("s2", "end");
        let update = open.slot.read_with(open.cx, |slot, _| slot.reads.answer_of_turn(read, turn, &[(1, "other", false)]).unwrap());
        // Shut, and the answer comes before the block has had time to close.
        open.slot.update(open.cx, |slot, cx| slot.toggle_old(1, cx));
        open.store.update(open.cx, |_, cx| cx.emit(update));
        open.cx.run_until_parked();
        open.cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(open.cx.debug_bounds("old-block").is_some(), still_there, "{turn}");
        frames(open.cx);
    }
}

#[gpui::test]
fn a_step_in_a_document_that_was_emptied_leaves_a_place(cx: &mut TestAppContext) {
    let mut open = shown("a.md", cx);
    open.removed();
    let read = FileRead { body: FileBody::Text { total_lines: 0, content: "".into(), truncated: false }, size: 0, ..open.read("s2", "") };
    let update = open.slot.read_with(open.cx, |slot, _| slot.reads.answer_marked(read).unwrap());
    open.answer(update);
    let slot = open.slot.clone();
    step(&slot, Step::Next, open.cx);
    let within = slot.read_with(open.cx, |slot, _| slot.readings.values().next().map(|page| page.column.top().1));
    let Some(within) = within else { panic!("no page") };
    assert!(f32::from(within).is_finite(), "{within:?}");
}

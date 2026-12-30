use fugue_store::{CodeState, CodeTab, FileBody, FileRead, SessionStore};
use gpui::{AppContext as _, Entity, TestAppContext};

use super::*;

/// A slot with one file open and an answer with a removed line taken in.
fn marked(cx: &mut TestAppContext) -> (Entity<CodeSlot>, CodeState) {
    let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
    let slot = cx.new(|cx| CodeSlot::new("window", store.clone(), cx));
    let mut state = CodeState::default();
    state.open("w", CodeTab { path: "a.rs".into(), ..CodeTab::default() });
    slot.update(cx, |slot, cx| slot.sync(true, false, &state, cx));
    let read = FileRead {
        body: FileBody::Text { content: "one\n".into(), total_lines: 1, truncated: false },
        language: "rust".into(),
        size: 4,
        resolved_path: "a.rs".into(),
        root_name: String::new(),
        several_roots: false,
        root_relative_path: String::new(),
        stamp: "s".into(),
        may_open: false,
    };
    let update = slot.read_with(cx, |slot, _| slot.reads.answer_marked(read).unwrap());
    store.update(cx, |_, cx| cx.emit(update));
    cx.run_until_parked();
    slot.update(cx, |slot, cx| {
        assert!(slot.follow_marks());
        slot.toggle_old(1, cx);
        assert!(slot.follow_marks());
    });
    (slot, state)
}

#[gpui::test]
fn old_text_is_not_held_behind_the_vault_gate(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let (slot, state) = marked(cx);
    slot.update(cx, |slot, cx| {
        slot.sync(true, true, &state, cx);
        assert!(slot.marks.of.is_none() && slot.marks.unfolding.is_empty());
    });
}

#[gpui::test]
fn a_closed_window_holds_no_old_text(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let (slot, _) = marked(cx);
    slot.update(cx, |slot, cx| {
        slot.close(cx);
        assert!(slot.marks.of.is_none() && slot.marks.unfolding.is_empty());
    });
}

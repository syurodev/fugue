//! The marks of the newest turn (FUG-711).

use crate::item::Kind;
use crate::row::{project, ProjectOptions, RowItem};

fn item(id: &str, turn: &str, kind: Kind) -> RowItem {
    let mut item = RowItem { id: id.into(), turn_id: turn.into(), kind, ..RowItem::default() };
    item.view.text = "made up".into();
    item
}

fn hook(id: &str, turn: &str) -> RowItem {
    let mut hook = item(id, turn, Kind::Notice);
    hook.meta.code = "hook".into();
    hook
}

/// Each row as `current_turn`, `preamble`, `unanswered`.
fn marks(items: &[RowItem]) -> Vec<(bool, bool, bool)> {
    let options = ProjectOptions { tail: true, running: true, ..ProjectOptions::default() };
    project(items, &options).rows.iter().map(|row| (row.current_turn, row.preamble, row.unanswered)).collect()
}

const OLDER: (bool, bool, bool) = (false, false, false);
const WAITS: (bool, bool, bool) = (true, false, true);
const HOOKS: (bool, bool, bool) = (true, true, false);
const ANSWER: (bool, bool, bool) = (true, false, false);

#[test]
fn a_message_waits_while_only_hooks_stand_with_it() {
    let asked = [item("a0", "turn-0", Kind::AssistantMessage), item("u", "turn-1", Kind::UserMessage)];
    assert_eq!(marks(&asked), [OLDER, WAITS]);
    let hooked = [asked[0].clone(), asked[1].clone(), hook("h1", "turn-1"), hook("h2", "turn-1")];
    assert_eq!(marks(&hooked), [OLDER, WAITS, HOOKS]);
    let mut call = item("t", "turn-1", Kind::ToolCall);
    call.meta.tool = "Read".into();
    let worked = [hooked[0].clone(), hooked[1].clone(), hooked[2].clone(), call];
    assert_eq!(marks(&worked), [OLDER, ANSWER, ANSWER], "one call in the group and it is an answer");
}

#[test]
fn a_message_sent_into_an_answered_turn_waits_for_nothing() {
    let items =
        [item("u", "turn-1", Kind::UserMessage), item("a", "turn-1", Kind::AssistantMessage), item("u2", "turn-1", Kind::UserMessage)];
    assert_eq!(marks(&items), [ANSWER, ANSWER, ANSWER]);
}

#[test]
fn a_thought_that_is_hidden_answers_nothing() {
    let mut thought = item("r", "turn-1", Kind::Reasoning);
    thought.view.text = String::new();
    assert_eq!(marks(&[item("u", "turn-1", Kind::UserMessage), thought]), [WAITS]);
}

#[test]
fn a_read_that_does_not_reach_the_newest_item_marks_nothing() {
    let rows = project(&[item("u", "turn-1", Kind::UserMessage)], &ProjectOptions::default()).rows;
    assert!(rows.iter().all(|row| !row.current_turn && !row.unanswered));
}

#[test]
fn a_hook_row_is_a_preamble_on_an_older_page_too() {
    let items = [item("u", "turn-1", Kind::UserMessage), hook("h", "turn-1"), item("a", "turn-1", Kind::AssistantMessage)];
    let rows = project(&items, &ProjectOptions::default()).rows;
    assert_eq!(rows.iter().map(|row| row.preamble).collect::<Vec<_>>(), [false, true, false]);
}

#[test]
fn an_answer_that_a_long_turn_left_before_the_window_counts() {
    let asked = [item("u2", "turn-1", Kind::UserMessage)];
    let marked = |older: Vec<RowItem>| {
        let options = ProjectOptions { tail: true, partial_turn: true, older, ..ProjectOptions::default() };
        project(&asked, &options).rows.iter().any(|row| row.unanswered)
    };
    assert!(!marked(vec![item("a", "turn-1", Kind::AssistantMessage)]));
    let nothing = vec![item("u", "turn-1", Kind::UserMessage), hook("h", "turn-1"), item("a0", "turn-0", Kind::AssistantMessage)];
    assert!(marked(nothing), "a message, hooks and another turn answer nothing");
}

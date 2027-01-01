//! What the reader uses stays open when the host would close it, and nothing else does.

use fugue_hostlink::pb::transcript::{transcript_row_spec::Detail, TranscriptReasoningRow};

use super::*;
use crate::tool_toggle_key;

const GROUP: usize = 2;

/// The group of `ready`, open or closed by the host.
fn host_says(s: &mut RowsState, open: bool) {
    s.rows[GROUP].group.as_mut().unwrap().open_by_default = open;
}

fn group_open(s: &RowsState) -> bool {
    let row = &s.rows[GROUP];
    s.is_open(&row.key, row.group.as_ref().unwrap().open_by_default)
}

/// The lines of the group become one fold, as the host does for four of a kind.
fn fold_lines(s: &mut RowsState) {
    let ids = vec!["w1".to_owned(), "w2".to_owned()];
    s.rows[GROUP].group.as_mut().unwrap().entries =
        vec![TranscriptGroupEntry { key: "sum:w1".into(), summary: true, item_ids: ids, ..Default::default() }];
}

fn fold_open(s: &RowsState) -> bool {
    let row = &s.rows[GROUP];
    s.fold_is_open(&row.key, &row.group.as_ref().unwrap().entries[0])
}

#[test]
fn a_group_in_use_stays_open_when_the_host_closes_it() {
    let mut s = ready();
    host_says(&mut s, true);
    s.keep_open_at(GROUP);
    host_says(&mut s, false);
    assert!(group_open(&s));
    let key = s.rows[GROUP].key.clone();
    let _ = s.toggle(&key, false);
    s.keep_open();
    assert!(!group_open(&s), "the reader closed it");
}

#[test]
fn a_group_nobody_uses_follows_the_host() {
    let mut s = ready();
    host_says(&mut s, true);
    s.keep_open_at(GROUP + 1);
    host_says(&mut s, false);
    assert!(!group_open(&s));
    s.keep_open();
    host_says(&mut s, true);
    assert!(group_open(&s), "a closed group was not taken for a choice");
}

#[test]
fn what_the_host_closes_by_itself_is_marked_so_that_it_is_rolled_up() {
    let mut s = ready();
    host_says(&mut s, true);
    let key = s.rows[GROUP].key.clone();
    assert_eq!(s.pressed(&key), None);
    // The next rows from the host have the group closed.
    let step = s.on_live("s", Live::State);
    let rows = vec![msg("u2", "user"), msg("a2", "assistant")];
    let items = vec![item("u2", 5, 1), item("a2", 6, 1)];
    let mut rows_then = vec![msg("u1", "user"), msg("a1", "assistant"), work("w1", &["w1", "w2"])];
    rows_then.extend(rows);
    s.on_window("s", tag(&step.reads), Ok(window(rows_then, items, 1, 6, 11)));
    assert!(!group_open(&s));
    assert!(s.pressed(&key).is_some(), "nothing says it closed just now");
}

#[test]
fn a_line_the_reader_opened_is_still_seen_when_its_neighbours_fold() {
    let mut s = ready();
    let _ = s.toggle(&tool_toggle_key("w2"), false);
    fold_lines(&mut s);
    assert!(fold_open(&s));
    // Closing the line leaves the fold as it is: it would go away under the pointer.
    host_says(&mut s, true);
    s.keep_open_at(GROUP);
    let _ = s.toggle(&tool_toggle_key("w2"), false);
    assert!(fold_open(&s));
}

#[test]
fn a_fold_with_no_line_opened_is_closed() {
    let mut s = ready();
    fold_lines(&mut s);
    assert!(!fold_open(&s));
}

#[test]
fn nested_lines_and_a_streaming_thought_in_use_stay_open() {
    let mut s = ready();
    host_says(&mut s, true);
    let entry = &mut s.rows[GROUP].group.as_mut().unwrap().entries[0];
    entry.child_item_ids = vec!["w2".into()];
    entry.nested_open_by_default = true;
    let thought = |streaming| {
        let detail = TranscriptReasoningRow { opens: true, open_by_default: streaming, ..Default::default() };
        TranscriptRowSpec { detail: Some(Detail::Reasoning(detail)), ..Default::default() }
    };
    s.items.get_mut("a1").unwrap().spec = Arc::new(thought(true));
    s.keep_open();
    s.items.get_mut("a1").unwrap().spec = Arc::new(thought(false));
    assert!(s.is_open("nested:w1", false));
    assert!(s.thought_is_open("a1"));
}

#[test]
fn a_row_with_other_contents_is_kept_and_the_rows_after_it_are_new() {
    let old = vec![msg("u1", "user"), work("w1", &["w1"])];
    let new = vec![msg("u1", "user"), work("w1", &["w1", "w2"]), msg("a1", "assistant")];
    let splice = crate::rows_apply::diff(&old, &new).unwrap();
    assert_eq!(splice, Splice { at: 1, removed: 1, inserted: 2, kept: 1 });
    assert_eq!(splice.parts(), (1..2, 2..2, 1));
    let other = vec![msg("u1", "user"), msg("a1", "assistant")];
    assert_eq!(crate::rows_apply::diff(&old, &other).unwrap().kept, 0);
}

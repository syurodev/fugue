//! The reads near the view, the reads that fail, the text held and the turn and tail reads that follow events
//! (the review of FUG-409): each rule of `rows_text.rs` and of the viewport as a plain test.

use fugue_hostlink::pb::transcript::TranscriptView;

use super::*;

/// A session of `n` user messages `m0..`, message `mI` at sequence `I + 1`, one turn each; the newest window holds all.
fn many(n: usize) -> RowsState {
    let mut s = RowsState::default();
    let first = s.select(Some("s".into()));
    let rows: Vec<_> = (0..n).map(|i| msg(&format!("m{i}"), "user")).collect();
    let items: Vec<_> = (0..n).map(|i| item(&format!("m{i}"), i as u64 + 1, 1)).collect();
    s.on_window("s", tag(&first.reads), Ok(window(rows, items, 1, n as u64, n as u64 + 5)));
    s
}

fn item_reads(reads: &[Read]) -> Vec<String> {
    reads.iter().filter_map(|r| if let Read::Item { item_id } = r { Some(item_id.clone()) } else { None }).collect()
}

fn text(id: &str, revision: u64, body: &str) -> ItemText {
    ItemText { item_id: id.into(), revision, sequence: 1, text: body.into(), truncated: false, content_locked: false, ..Default::default() }
}

fn failure() -> RpcFailure {
    RpcFailure { code: "unavailable".into() }
}

fn entry(id: &str, sequence: u64, revision: u64, body: &str) -> Entry {
    Entry {
        item_id: id.into(),
        kind: TranscriptKind::UserMessage,
        sequence,
        revision,
        metadata: Default::default(),
        view: TranscriptView { text: body.into(), ..Default::default() },
        content_locked: false,
    }
}

#[test]
fn only_the_messages_near_the_view_are_read_newest_first_four_at_a_time() {
    let mut s = RowsState::default();
    let first = s.select(Some("s".into()));
    let rows: Vec<_> = (0..300).map(|i| msg(&format!("m{i}"), "user")).collect();
    let items: Vec<_> = (0..300).map(|i| item(&format!("m{i}"), i as u64 + 1, 1)).collect();
    let step = s.on_window("s", tag(&first.reads), Ok(window(rows, items, 1, 300, 305)));
    // Until the view says where it is, the tail is the view: the newest four, newest first.
    assert_eq!(item_reads(&step.reads), vec!["m299", "m298", "m297", "m296"]);
    // The view moves to row 100: four reads are still out, so nothing more is asked yet.
    assert!(item_reads(&s.viewport(100, 3)).is_empty());
    // As they answer, only rows within 30 before and 60 after row 100 are asked for, newest first.
    let mut asked = Vec::new();
    for id in ["m299", "m298", "m297", "m296"] {
        asked.extend(item_reads(&s.on_item("s", id, Ok(text(id, 1, "t"))).reads));
    }
    assert_eq!(asked, vec!["m159", "m158", "m157", "m156"]);
}

#[test]
fn a_message_that_scrolled_out_of_range_is_asked_for_again_when_it_comes_back() {
    let mut s = many(300);
    for id in ["m299", "m298", "m297", "m296"] {
        s.on_item("s", id, Ok(text(id, 1, "t")));
    }
    // The view is at the top: the first rows are read, not the ones far below.
    let asked = item_reads(&s.viewport(10, 3));
    assert!(asked.iter().all(|id| id[1..].parse::<usize>().is_ok_and(|ix| ix < 70)), "{asked:?}");
    // Back at the tail the ones in range there that were never read are the next.
    for id in &asked {
        s.on_item("s", id, Ok(text(id, 1, "t")));
    }
    let asked = item_reads(&s.viewport(295, 3));
    assert!(asked.iter().all(|id| id[1..].parse::<usize>().is_ok_and(|ix| ix >= 265)), "{asked:?}");
}

#[test]
fn a_failed_text_read_is_not_asked_again_until_an_event_or_the_view_moves() {
    let mut s = many(3);
    let step = s.viewport(0, 0);
    assert!(item_reads(&step).is_empty(), "the first window already asked for all three");
    let step = s.on_item("s", "m2", Err(failure()));
    assert!(item_reads(&step.reads).is_empty(), "no hot loop on a failing host");
    let step = s.on_live("s", Live::State);
    assert_eq!(item_reads(&step.reads), vec!["m2"]);
    s.on_item("s", "m2", Err(failure()));
    assert_eq!(item_reads(&s.viewport(1, 0)), vec!["m2"]);
}

#[test]
fn a_text_read_that_answered_is_not_asked_again_until_a_resync_a_snapshot_or_an_unlock() {
    let mut s = many(2);
    s.on_item("s", "m1", Ok(text("m1", 1, "a")));
    s.on_item("s", "m0", Ok(text("m0", 1, "b")));
    let tail = s.on_live("s", Live::State);
    assert!(item_reads(&tail.reads).is_empty());
    // m1 is at revision 2 now: it is read once, and the host answers with the older text.
    let rows = vec![msg("m0", "user"), msg("m1", "user")];
    let step = s.on_window("s", tag(&tail.reads), Ok(window(rows, vec![item("m1", 2, 2)], 2, 2, 9)));
    assert_eq!(item_reads(&step.reads), vec!["m1"]);
    s.on_item("s", "m1", Ok(text("m1", 1, "old")));
    assert!(item_reads(&s.on_live("s", Live::State).reads).is_empty(), "tried at this revision");
    assert_eq!(item_reads(&s.on_live("s", Live::Resync).reads), vec!["m1"], "a resync forgets what was tried");
    // A locked answer is kept as a lock; an unlock lets the message be read again.
    s.on_item("s", "m1", Ok(ItemText { content_locked: true, ..text("m1", 2, "") }));
    assert!(s.locked());
    assert!(item_reads(&s.on_live("s", Live::State).reads).is_empty());
    let step = s.on_live("s", Live::Snapshot { entries: vec![], content_locked: false });
    assert!(!s.locked());
    assert_eq!(item_reads(&step.reads), vec!["m1"]);
}

#[test]
fn a_failed_older_page_keeps_the_hosts_cursor_and_the_next_move_asks_again() {
    let mut s = many(40);
    s.has_more = true;
    s.next_before = 7;
    let asked = s.viewport(0, 3);
    assert_eq!(rows_reads(&asked), vec![RowsRequest::older(7)]);
    let step = s.on_window("s", tag(&asked), Err(failure()));
    assert!(s.has_more() && rows_reads(&step.reads).is_empty());
    assert_eq!(rows_reads(&s.viewport(1, 3)), vec![RowsRequest::older(7)]);
}

#[test]
fn a_failed_first_window_is_read_again_by_retry() {
    let mut s = RowsState::default();
    let first = s.select(Some("s".into()));
    // An error the first read is not repeated for.
    s.on_window("s", tag(&first.reads), Err(RpcFailure { code: "internal".into() }));
    assert_eq!(s.phase(), Phase::Failed);
    assert_eq!(rows_reads(&s.retry()), vec![RowsRequest::newest()]);
    assert_eq!(s.phase(), Phase::Loading);
    assert!(s.retry().is_empty(), "one read at a time");
}

#[test]
fn an_event_for_an_item_the_rows_do_not_hold_asks_for_the_tail_and_no_turn() {
    let mut s = ready();
    s.window_start = 5;
    let step = s.on_live("s", Live::Item(Box::new(entry("old", 2, 1, "x"))));
    assert_eq!(rows_reads(&step.reads), vec![RowsRequest::from(6)]);
    let tail = tag(&step.reads);
    let step = s.on_window("s", tail, Ok(window(vec![], vec![], 5, 6, 12)));
    assert!(rows_reads(&step.reads).is_empty(), "no turn read for an item no list holds");
}

#[test]
fn a_held_item_of_an_older_turn_asks_for_its_turn_and_the_tail() {
    let mut s = ready();
    s.window_start = 5;
    let step = s.on_live("s", Live::Item(Box::new(entry("w2", 4, 2, "x"))));
    let tail = tag(&step.reads);
    let step = s.on_window("s", tail, Ok(window(vec![], vec![], 5, 6, 12)));
    assert_eq!(rows_reads(&step.reads), vec![RowsRequest::turn_of(4)]);
}

#[test]
fn each_tail_read_starts_from_the_newest_item_the_last_one_returned() {
    let mut s = ready();
    let step = s.on_live("s", Live::State);
    assert_eq!(rows_reads(&step.reads), vec![RowsRequest::from(6)]);
    let step = s.on_window("s", tag(&step.reads), Ok(window(vec![msg("u2", "user")], vec![item("u2", 5, 1)], 5, 12, 20)));
    assert!(step.reads.iter().all(|r| !matches!(r, Read::Rows { .. })));
    let step = s.on_live("s", Live::State);
    assert_eq!(rows_reads(&step.reads), vec![RowsRequest::from(12)]);
    // A window that holds no stored item (end 0) leaves the start where it was.
    let step = s.on_window("s", tag(&step.reads), Ok(window(vec![], vec![], 0, 0, 21)));
    assert!(step.reads.is_empty());
    assert_eq!(rows_reads(&s.on_live("s", Live::State).reads), vec![RowsRequest::from(12)]);
}

#[test]
fn opening_a_session_reads_the_tail_once_when_the_snapshot_holds_nothing_newer() {
    let mut s = RowsState::default();
    let first = s.select(Some("s".into()));
    assert_eq!(rows_reads(&first.reads).len(), 1);
    // The snapshot arrives while the first read is out: it asks for nothing.
    let snap = s.on_live("s", Live::Snapshot { entries: vec![entry("m0", 1, 1, "x")], content_locked: false });
    assert!(rows_reads(&snap.reads).is_empty());
    let step = s.on_window("s", tag(&first.reads), Ok(window(vec![msg("m0", "user")], vec![item("m0", 1, 1)], 1, 1, 5)));
    assert!(rows_reads(&step.reads).is_empty(), "the window already holds what the snapshot names");
}

#[test]
fn a_snapshot_newer_than_the_first_window_reads_the_tail_again_and_one_that_is_not_does_not() {
    let mut s = RowsState::default();
    let first = s.select(Some("s".into()));
    s.on_live("s", Live::Snapshot { entries: vec![entry("m1", 2, 1, "x")], content_locked: false });
    let step = s.on_window("s", tag(&first.reads), Ok(window(vec![msg("m0", "user")], vec![item("m0", 1, 1)], 1, 1, 5)));
    assert_eq!(rows_reads(&step.reads), vec![RowsRequest::from(1)]);
    let later = s.on_live("s", Live::Snapshot { entries: vec![entry("m0", 1, 1, "x")], content_locked: false });
    assert!(rows_reads(&later.reads).is_empty(), "the windows read hold what it names");
}

#[test]
fn a_streaming_text_that_a_durable_item_confirms_stops_being_a_delta() {
    let mut s = ready();
    s.on_live("s", deltas(vec![delta("a2", 1, "hello")]));
    assert_eq!(s.text("a2").map(|t| t.delta), Some(true));
    let step = s.on_live("s", Live::Item(Box::new(entry("a2", 6, 1, "hello"))));
    assert_eq!(s.text("a2").map(|t| t.delta), Some(false));
    assert_eq!(step.change.touched, vec!["a2".to_owned()]);
}

#[test]
fn the_first_delta_of_an_unknown_item_waits_for_the_window_that_names_it() {
    let mut s = ready();
    let step = s.on_live("s", deltas(vec![delta("new", 1, "first words")]));
    assert!(s.text("new").is_none());
    let rows = vec![msg("u2", "user"), msg("a2", "assistant"), msg("new", "assistant")];
    let step = s.on_window("s", tag(&step.reads), Ok(window(rows, vec![item("new", 0, 0)], 5, 6, 12)));
    assert_eq!(s.text("new").map(|t| t.body.to_string()), Some("first words".to_owned()));
    assert!(step.change.touched.contains(&"new".to_owned()));
}

#[test]
fn the_lock_comes_from_a_delta_snapshot_too_and_a_locked_message_is_not_read() {
    let mut s = ready();
    s.on_live("s", Live::Deltas { items: vec![], content_locked: true });
    assert!(s.locked());
    s.on_live("s", Live::Snapshot { entries: vec![], content_locked: false });
    assert!(!s.locked());
}

#[test]
fn a_text_the_host_cut_says_so() {
    let mut s = ready();
    let mut cut = entry("a2", 6, 2, "long");
    cut.view.truncated = true;
    s.on_live("s", Live::Item(Box::new(cut)));
    assert_eq!(s.text("a2").map(|t| t.truncated), Some(true));
}

#[test]
fn the_text_held_is_bounded_and_the_ones_far_from_the_view_go_first_and_are_read_again_when_seen() {
    let mut s = many(300);
    s.set_budget(1000);
    s.viewport(290, 3);
    for i in 0..300 {
        let id = format!("m{i}");
        s.on_item("s", &id, Ok(text(&id, 1, &"x".repeat(10))));
    }
    assert!(s.text_bytes <= 1000, "{}", s.text_bytes);
    // The ones around the view stayed; the farthest one is gone.
    assert!(s.text("m299").is_some() && s.text("m0").is_none());
    // Back at the top the dropped ones in range are read again.
    let asked = item_reads(&s.viewport(0, 0));
    assert!(!asked.is_empty() && asked.iter().all(|id| id[1..].parse::<usize>().is_ok_and(|ix| ix < 60)), "{asked:?}");
}

#[cfg(test)]
#[path = "rows_window_text_tests.rs"]
mod window_tests;

#[cfg(test)]
#[path = "rows_thought_tests.rs"]
mod thought_tests;

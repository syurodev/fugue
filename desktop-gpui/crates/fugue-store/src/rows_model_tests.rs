//! The row projection's contract as plain tests: the tail replace (rows that name sequence-0 items included), the turn
//! read rule, older pages with a repeated key, a stale response, deltas and the one tail read per new item id.

use fugue_hostlink::pb::transcript::{TranscriptGroupEntry, TranscriptKind, TranscriptRowItem, TranscriptRowSpec, TranscriptWorkGroup};
use fugue_hostlink::{Delta, Entry};

use super::*;

fn msg(key: &str, kind: &str) -> TranscriptRowRecord {
    TranscriptRowRecord { key: key.into(), r#type: kind.into(), item_id: key.into(), ..Default::default() }
}

fn work(first: &str, ids: &[&str]) -> TranscriptRowRecord {
    TranscriptRowRecord {
        key: format!("work:{first}"),
        r#type: "work".into(),
        group: Some(TranscriptWorkGroup {
            item_ids: ids.iter().map(|s| (*s).into()).collect(),
            entries: ids.iter().map(|s| TranscriptGroupEntry { key: (*s).into(), item_id: (*s).into(), ..Default::default() }).collect(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn item(id: &str, sequence: u64, revision: u64) -> TranscriptRowItem {
    TranscriptRowItem { item_id: id.into(), revision, sequence, spec: Some(TranscriptRowSpec::default()), message: None }
}

fn window(rows: Vec<TranscriptRowRecord>, items: Vec<TranscriptRowItem>, start: u64, end: u64, sequence: u64) -> Box<RowsWindow> {
    Box::new(RowsWindow {
        rows,
        items,
        has_more: false,
        next_before_sequence: 0,
        sequence,
        start_sequence: start,
        end_sequence: end,
        partial_turn: false,
    })
}

fn keys(state: &RowsState) -> Vec<&str> {
    state.rows().iter().map(|r| r.key.as_str()).collect()
}

/// The tag of the one rows read in a list of reads.
fn tag(reads: &[Read]) -> u64 {
    let tags: Vec<u64> = reads.iter().filter_map(|r| if let Read::Rows { tag, .. } = r { Some(*tag) } else { None }).collect();
    assert_eq!(tags.len(), 1, "{reads:?}");
    tags[0]
}

fn rows_reads(reads: &[Read]) -> Vec<RowsRequest> {
    reads.iter().filter_map(|r| if let Read::Rows { request, .. } = r { Some(*request) } else { None }).collect()
}

/// A selected session whose newest window is applied: user u1 (1), assistant a1 (2), a group of w1 w2 (3, 4), user u2
/// (5) and assistant a2 (6); the window starts at 1.
fn ready() -> RowsState {
    let mut s = RowsState::default();
    let first = s.select(Some("s".into()));
    assert_eq!(rows_reads(&first.reads), vec![RowsRequest::newest()]);
    let rows = vec![msg("u1", "user"), msg("a1", "assistant"), work("w1", &["w1", "w2"]), msg("u2", "user"), msg("a2", "assistant")];
    let items = vec![item("u1", 1, 1), item("a1", 2, 1), item("w1", 3, 1), item("w2", 4, 1), item("u2", 5, 1), item("a2", 6, 1)];
    let mut w = window(rows, items, 1, 6, 10);
    w.has_more = true;
    w.next_before_sequence = 1;
    let step = s.on_window("s", tag(&first.reads), Ok(w));
    assert!(step.change.reset);
    s
}

#[test]
fn the_first_window_fills_the_list_and_reads_the_texts_of_the_newest_messages_first() {
    let mut s = RowsState::default();
    let first = s.select(Some("s".into()));
    let rows = vec![msg("u1", "user"), msg("a1", "assistant")];
    let step = s.on_window("s", tag(&first.reads), Ok(window(rows, vec![item("u1", 1, 1), item("a1", 2, 1)], 1, 2, 3)));
    assert_eq!((s.phase(), keys(&s)), (Phase::Ready, vec!["u1", "a1"]));
    assert_eq!(step.reads, vec![Read::Item { item_id: "a1".into() }, Read::Item { item_id: "u1".into() }]);
}

#[test]
fn a_tail_read_starts_at_the_newest_item_read_and_replaces_the_rows_at_or_after_its_turn() {
    let mut s = ready();
    let step = s.on_live("s", Live::State);
    assert_eq!(rows_reads(&step.reads), vec![RowsRequest::from(6)]);
    // The host answers with the last turn (it starts at 5): a reply was added to it.
    let rows = vec![msg("u2", "user"), msg("a2", "assistant"), msg("a3", "assistant")];
    let items = vec![item("u2", 5, 1), item("a2", 6, 1), item("a3", 8, 1)];
    let step = s.on_window("s", tag(&step.reads), Ok(window(rows, items, 5, 8, 11)));
    assert_eq!(keys(&s), vec!["u1", "a1", "work:w1", "u2", "a2", "a3"]);
    // The last turn went and came back; only the new row is a change.
    assert_eq!(step.change.splice, Some(Splice { at: 5, removed: 0, inserted: 1 }));
    assert_eq!(step.change.touched, vec!["a3".to_owned()]);
}

#[test]
fn a_tail_replace_drops_a_row_that_names_an_item_still_streaming_and_a_vanished_row() {
    let mut s = ready();
    // A streaming item has no sequence; its row stands at the tail.
    let step = s.on_live("s", Live::State);
    let rows = vec![
        msg("u1", "user"),
        msg("a1", "assistant"),
        work("w1", &["w1", "w2"]),
        msg("u2", "user"),
        msg("a2", "assistant"),
        msg("live", "assistant"),
    ];
    let step = s.on_window("s", tag(&step.reads), Ok(window(rows, vec![item("live", 0, 0)], 1, 6, 11)));
    assert_eq!(keys(&s).last(), Some(&"live"));
    assert!(step.change.splice.is_some());
    // The next tail no longer has it, and has the durable item at sequence 7 instead.
    let step = s.on_live("s", Live::State);
    let rows = vec![
        msg("u1", "user"),
        msg("a1", "assistant"),
        work("w1", &["w1", "w2"]),
        msg("u2", "user"),
        msg("a2", "assistant"),
        msg("final", "assistant"),
    ];
    s.on_window("s", tag(&step.reads), Ok(window(rows, vec![item("final", 7, 1)], 1, 7, 12)));
    assert_eq!(keys(&s), vec!["u1", "a1", "work:w1", "u2", "a2", "final"]);
}

#[test]
fn a_tail_replace_keeps_rows_older_than_the_window_start() {
    let mut s = ready();
    // An older page brought a row older than the window start: it must stay.
    let older = s.request_older();
    s.on_window("s", tag(&older), Ok(window(vec![msg("o1", "user")], vec![item("o1", 1, 1)], 1, 1, 10)));
    assert_eq!(keys(&s)[0], "o1");
    // A tail read from sequence 5 (a newer window start) replaces only rows at or after 5.
    s.window_start = 5;
    let step = s.on_live("s", Live::State);
    s.on_window("s", tag(&step.reads), Ok(window(vec![msg("u2", "user"), msg("b", "assistant")], vec![item("b", 7, 1)], 5, 7, 11)));
    assert_eq!(keys(&s), vec!["o1", "u1", "a1", "work:w1", "u2", "b"]);
}

#[test]
fn a_turn_read_replaces_only_that_turns_rows_and_leaves_newer_and_streaming_rows() {
    let mut s = ready();
    // A streaming row at the tail.
    let step = s.on_live("s", Live::State);
    let rows = vec![
        msg("u1", "user"),
        msg("a1", "assistant"),
        work("w1", &["w1", "w2"]),
        msg("u2", "user"),
        msg("a2", "assistant"),
        msg("live", "assistant"),
    ];
    s.on_window("s", tag(&step.reads), Ok(window(rows, vec![item("live", 0, 0)], 1, 6, 11)));
    s.window_start = 5;
    // An event for the item at sequence 3 (older than the window start 5): a turn read, and the newest turn too.
    let event = Entry {
        item_id: "w2".into(),
        kind: TranscriptKind::ToolCall,
        sequence: 3,
        revision: 2,
        metadata: Default::default(),
        view: Default::default(),
        content_locked: false,
    };
    let step = s.on_live("s", Live::Item(Box::new(event)));
    assert_eq!(rows_reads(&step.reads), vec![RowsRequest::from(6)]);
    let tail = tag(&step.reads);
    let step = s.on_window(
        "s",
        tail,
        Ok(window(vec![msg("u2", "user"), msg("a2", "assistant"), msg("live", "assistant")], vec![item("live", 0, 0)], 5, 6, 12)),
    );
    assert_eq!(rows_reads(&step.reads), vec![RowsRequest::turn_of(3)]);
    // The turn holding sequence 3 spans [1, 4]: its group is rewritten (now with a third item), the rest stays.
    let turn = vec![msg("u1", "user"), msg("a1", "assistant"), work("w1", &["w1", "w2", "w9"])];
    s.on_window("s", tag(&step.reads), Ok(window(turn, vec![item("w9", 4, 1)], 1, 4, 12)));
    assert_eq!(keys(&s), vec!["u1", "a1", "work:w1", "u2", "a2", "live"]);
    assert_eq!(s.rows()[2].group.as_ref().map(|g| g.item_ids.len()), Some(3));
}

#[test]
fn a_turn_read_never_touches_a_row_whose_items_have_sequence_zero() {
    let mut rows = vec![msg("a", "assistant"), msg("live", "assistant")];
    let held = |id: &str| if id == "live" { 0 } else { 3 };
    let splice = turn_replace(&mut rows, vec![msg("a", "assistant")], 1, 9, &held);
    assert_eq!(rows.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(), vec!["a", "live"]);
    assert_eq!(splice, None);
}

#[test]
fn an_older_page_goes_in_front_and_keeps_the_row_already_held_when_a_key_repeats() {
    let mut s = ready();
    let reads = s.request_older();
    assert_eq!(rows_reads(&reads), vec![RowsRequest::older(1)]);
    // A second call while the read is in flight asks for nothing more.
    assert!(rows_reads(&s.request_older()).is_empty());
    let held_group = work("w1", &["w1", "w2"]);
    let mut repeated = held_group.clone();
    if let Some(g) = repeated.group.as_mut() {
        g.header = "older copy".into();
    }
    let mut page = window(vec![msg("o1", "user"), repeated], vec![item("o1", 0, 1)], 0, 0, 10);
    page.has_more = false;
    let step = s.on_window("s", tag(&reads), Ok(page));
    assert_eq!(step.change.prepended, 1);
    assert_eq!(keys(&s)[..2], ["o1", "u1"]);
    let kept = s.rows().iter().find(|r| r.key == "work:w1").and_then(|r| r.group.as_ref()).map(|g| g.header.clone());
    assert_eq!(kept.as_deref(), Some(""), "the held group stays");
    assert!(!s.has_more());
    assert!(rows_reads(&s.request_older()).is_empty(), "no more pages");
}

#[test]
fn a_response_below_the_last_applied_sequence_is_dropped() {
    let mut s = ready();
    let step = s.on_live("s", Live::State);
    let before: Vec<String> = keys(&s).iter().map(|k| (*k).to_owned()).collect();
    let step = s.on_window("s", tag(&step.reads), Ok(window(vec![msg("zzz", "user")], vec![item("zzz", 9, 1)], 1, 9, 9)));
    assert_eq!(step.change, Change::default());
    assert_eq!(keys(&s), before);
    assert!(s.item("zzz").is_none());
}

#[test]
fn only_one_rows_read_is_in_flight_and_events_meanwhile_make_one_more_read() {
    let mut s = ready();
    let first = s.on_live("s", Live::State);
    assert_eq!(rows_reads(&first.reads).len(), 1);
    for _ in 0..5 {
        assert!(rows_reads(&s.on_live("s", Live::State).reads).is_empty());
    }
    let step = s.on_window("s", tag(&first.reads), Ok(window(vec![], vec![], 1, 6, 11)));
    assert_eq!(rows_reads(&step.reads).len(), 1, "the events that came meanwhile are one read");
}

#[test]
fn an_answer_for_another_session_or_an_old_tag_changes_nothing() {
    let mut s = ready();
    let step = s.on_live("s", Live::State);
    let t = tag(&step.reads);
    assert_eq!(s.on_window("other", t, Ok(window(vec![], vec![], 0, 0, 99))).change, Change::default());
    assert_eq!(s.on_window("s", t + 7, Ok(window(vec![], vec![], 0, 0, 99))).change, Change::default());
    assert_eq!(keys(&s).len(), 5);
}

fn delta(id: &str, base: u64, text: &str) -> Delta {
    Delta { item_id: id.into(), base_revision: base, kind: TranscriptKind::AssistantMessage, text: text.into(), truncated: false }
}

fn deltas(items: Vec<Delta>) -> Live {
    Live::Deltas { items, content_locked: false }
}

#[test]
fn a_delta_changes_the_text_of_an_item_the_rows_hold_and_asks_for_nothing() {
    let mut s = ready();
    let reads = s.on_live("s", deltas(vec![delta("a2", 1, "hel")])).reads;
    assert!(reads.is_empty());
    let step = s.on_live("s", deltas(vec![delta("a2", 1, "hello")]));
    assert!(step.reads.is_empty());
    assert_eq!(step.change.touched, vec!["a2".to_owned()]);
    let text = s.text("a2").map(|t| (t.body.to_string(), t.delta));
    assert_eq!(text, Some(("hello".to_owned(), true)));
}

#[test]
fn a_delta_older_than_the_durable_text_is_ignored() {
    let mut s = ready();
    let durable = Entry {
        item_id: "a2".into(),
        kind: TranscriptKind::AssistantMessage,
        sequence: 6,
        revision: 3,
        metadata: Default::default(),
        view: fugue_hostlink::pb::transcript::TranscriptView { text: "final".into(), ..Default::default() },
        content_locked: false,
    };
    s.on_live("s", Live::Item(Box::new(durable)));
    let step = s.on_live("s", deltas(vec![delta("a2", 2, "stale")]));
    assert!(step.change.touched.is_empty());
    assert_eq!(s.text("a2").map(|t| t.body.to_string()), Some("final".to_owned()));
}

#[test]
fn an_unknown_item_id_asks_for_exactly_one_tail_read_however_many_deltas_follow() {
    let mut s = ready();
    let step = s.on_live("s", deltas(vec![delta("new", 1, "a")]));
    assert_eq!(rows_reads(&step.reads), vec![RowsRequest::from(6)]);
    let read = tag(&step.reads);
    // More deltas for the same id while the read is out, and a batch that repeats it: no further read.
    assert!(rows_reads(&s.on_live("s", deltas(vec![delta("new", 1, "ab")])).reads).is_empty());
    assert!(rows_reads(&s.on_live("s", deltas(vec![delta("new", 1, "abc"), delta("new", 1, "abcd")])).reads).is_empty());
    // The answer names the item (streaming, sequence 0): it is held now and its deltas apply.
    let rows = vec![
        msg("u1", "user"),
        msg("a1", "assistant"),
        work("w1", &["w1", "w2"]),
        msg("u2", "user"),
        msg("a2", "assistant"),
        msg("new", "assistant"),
    ];
    let step = s.on_window("s", read, Ok(window(rows, vec![item("new", 0, 0)], 1, 6, 11)));
    // The deltas that came meanwhile asked for no read of their own, so nothing is left to read.
    assert!(rows_reads(&step.reads).is_empty());
    let step = s.on_live("s", deltas(vec![delta("new", 1, "abcde")]));
    assert!(step.reads.is_empty());
    assert_eq!(s.text("new").map(|t| t.body.to_string()), Some("abcde".to_owned()));
}

#[test]
fn a_message_text_is_read_once_per_revision_and_never_for_an_item_with_no_sequence() {
    let mut s = ready();
    let step = s.on_live("s", Live::State);
    let rows = vec![msg("u1", "user"), msg("live", "assistant")];
    let step = s.on_window("s", tag(&step.reads), Ok(window(rows, vec![item("live", 0, 0), item("u1", 1, 1)], 1, 1, 11)));
    assert!(!step.reads.contains(&Read::Item { item_id: "live".into() }));
    let item_reads = step.reads.iter().filter(|r| matches!(r, Read::Item { .. })).count();
    assert!(item_reads <= 4);
    // A failed read is not asked again at once; it is after the next event.
    let step = s.on_item("s", "u1", Err(RpcFailure { code: "unavailable".into() }));
    assert!(!step.reads.contains(&Read::Item { item_id: "u1".into() }));
    let step = s.on_live("s", Live::State);
    assert!(step.reads.contains(&Read::Item { item_id: "u1".into() }));
}

#[test]
fn a_failed_first_window_is_a_failure_and_a_later_event_reads_again() {
    let mut s = RowsState::default();
    let first = s.select(Some("s".into()));
    let step = s.on_window("s", tag(&first.reads), Err(RpcFailure { code: "unavailable".into() }));
    assert_eq!(s.phase(), Phase::Failed);
    assert!(step.reads.is_empty());
    let retry = s.on_live("s", Live::Resync);
    assert_eq!(rows_reads(&retry.reads), vec![RowsRequest::newest()]);
}

#[test]
fn selecting_another_session_starts_over_and_a_late_answer_for_the_old_one_is_ignored() {
    let mut s = ready();
    let step = s.select(Some("t".into()));
    assert!(step.change.reset && s.rows().is_empty());
    assert_eq!(s.phase(), Phase::Loading);
    assert_eq!(s.on_window("s", 1, Ok(window(vec![msg("x", "user")], vec![], 1, 1, 1))).change, Change::default());
    assert!(s.rows().is_empty());
}

#[test]
fn a_group_is_open_by_the_hosts_default_until_the_user_chooses() {
    let mut s = ready();
    assert!(s.is_open("work:w1", true) && !s.is_open("work:w1", false));
    s.toggle("work:w1", true);
    assert!(!s.is_open("work:w1", true));
    s.toggle("work:w1", true);
    assert!(s.is_open("work:w1", true));
}

#[test]
fn rows_naming_an_item_are_found_through_group_entries() {
    let s = ready();
    assert_eq!(s.rows_naming(&["w2".to_owned()]), vec![2]);
    assert_eq!(s.rows_naming(&["u2".to_owned(), "a1".to_owned()]), vec![1, 3]);
}

#[path = "rows_text_tests.rs"]
mod text_tests;

#[test]
fn a_change_of_a_resumed_run_reads_the_older_turn_of_the_row_that_names_it() {
    let mut s = ready();
    // The row w1 (sequence 3) is a SendMessage that resumed `run`, an item far above that the list does not hold.
    s.items.get_mut("w1").unwrap().spec = Arc::new(TranscriptRowSpec { resumed_run_id: "run".into(), ..Default::default() });
    s.window_start = 5;
    let entry = |id: &str| {
        Box::new(Entry {
            item_id: id.into(),
            kind: TranscriptKind::Subagent,
            sequence: 1,
            revision: 4,
            metadata: Default::default(),
            view: Default::default(),
            content_locked: false,
        })
    };
    let step = s.on_live("s", Live::Item(entry("other")));
    assert_eq!(rows_reads(&step.reads), vec![RowsRequest::from(6)]);
    assert!(s.want_turns.is_empty());
    let _ = s.on_live("s", Live::Item(entry("run")));
    assert_eq!(s.want_turns.iter().copied().collect::<Vec<_>>(), vec![3]);
}

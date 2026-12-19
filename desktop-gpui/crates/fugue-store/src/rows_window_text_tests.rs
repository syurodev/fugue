//! The text a rows window carries (FUG-410): messages are drawn from it with no read, "Show more" reads one item,
//! the text a window left out is read near the view, and deltas still apply on top of it.

use fugue_hostlink::pb::transcript::TranscriptMessageText;

use super::*;

fn message(body: &str) -> TranscriptMessageText {
    TranscriptMessageText { text: body.into(), ..Default::default() }
}

/// An item whose window carries `m`.
fn carrying(id: &str, sequence: u64, revision: u64, m: TranscriptMessageText) -> TranscriptRowItem {
    TranscriptRowItem { message: Some(m), ..item(id, sequence, revision) }
}

fn cut(body: &str, omitted: u64) -> TranscriptMessageText {
    TranscriptMessageText {
        truncated: true,
        omitted_bytes: omitted,
        note: "cut".into(),
        show_more_label: "Show more".into(),
        ..message(body)
    }
}

fn left_out() -> TranscriptMessageText {
    TranscriptMessageText { text_deferred: true, placeholder: "Loading".into(), ..Default::default() }
}

/// A selected session whose first window names `m0..` as user messages with these messages, one turn each.
fn carried(messages: Vec<TranscriptMessageText>) -> (RowsState, Step) {
    let mut s = RowsState::default();
    let first = s.select(Some("s".into()));
    let rows: Vec<_> = (0..messages.len()).map(|i| msg(&format!("m{i}"), "user")).collect();
    let n = messages.len() as u64;
    let items: Vec<_> = messages.into_iter().enumerate().map(|(i, m)| carrying(&format!("m{i}"), i as u64 + 1, 1, m)).collect();
    let step = s.on_window("s", tag(&first.reads), Ok(window(rows, items, 1, n, n + 5)));
    (s, step)
}

fn content(all: &str) -> Vec<u8> {
    format!(r#"{{"Text":{all:?}}}"#).into_bytes()
}

fn whole(id: &str, revision: u64, view: &str, all: &str) -> ItemText {
    ItemText { truncated: true, content: content(all), ..text(id, revision, view) }
}

#[test]
fn a_window_carries_the_text_of_its_messages_so_no_item_is_read() {
    let (s, step) = carried(vec![message("first"), message("second"), message("third")]);
    assert!(item_reads(&step.reads).is_empty(), "{:?}", step.reads);
    assert_eq!(
        s.text("m1").map(|t| (t.body.to_string(), t.revision, t.delta, t.truncated, t.full)),
        Some(("second".into(), 1, false, false, false))
    );
    assert_eq!(step.change.touched.len(), 3);
    // Scrolling about asks for nothing either.
    let mut s = s;
    assert!(item_reads(&s.viewport(0, 0)).is_empty() && item_reads(&s.viewport(2, 0)).is_empty());
}

#[test]
fn the_wording_of_a_message_stays_with_its_item_and_its_text_with_the_text() {
    let (s, _) = carried(vec![cut("head", 900)]);
    let words = s.item("m0").and_then(|i| i.message.as_deref());
    let words = words.map(|m| (m.text.as_str(), m.note.as_str(), m.show_more_label.as_str(), m.omitted_bytes));
    assert_eq!(words, Some(("", "cut", "Show more", 900)));
    assert_eq!(s.text("m0").map(|t| (t.body.to_string(), t.truncated)), Some(("head".into(), true)));
}

#[test]
fn show_more_reads_that_one_item_and_the_whole_text_replaces_the_cut() {
    let (mut s, _) = carried(vec![cut("head", 900), message("other")]);
    let reads = s.show_more("m0");
    assert_eq!(item_reads(&reads), vec!["m0"]);
    assert!(item_reads(&s.show_more("m0")).is_empty(), "one read in flight");
    let step = s.on_item("s", "m0", Ok(whole("m0", 1, "head", "head and the rest")));
    assert_eq!(step.change.touched, vec!["m0".to_owned()]);
    assert_eq!(s.text("m0").map(|t| (t.body.to_string(), t.full, t.truncated)), Some(("head and the rest".into(), true, false)));
    assert!(s.text("m1").is_some_and(|t| &*t.body == "other"), "no other item was read");
}

#[test]
fn a_refresh_of_the_window_does_not_put_the_cut_back_over_the_whole_text() {
    let (mut s, _) = carried(vec![cut("head", 900)]);
    s.show_more("m0");
    s.on_item("s", "m0", Ok(whole("m0", 1, "head", "head and the rest")));
    let tail = s.on_live("s", Live::State);
    let again = vec![carrying("m0", 1, 1, cut("head", 900))];
    s.on_window("s", tag(&tail.reads), Ok(window(vec![msg("m0", "user")], again, 1, 1, 12)));
    assert_eq!(s.text("m0").map(|t| (t.body.to_string(), t.full)), Some(("head and the rest".into(), true)));
    // A new revision brings its own text, cut again.
    let tail = s.on_live("s", Live::State);
    let newer = vec![carrying("m0", 1, 2, cut("new head", 5))];
    s.on_window("s", tag(&tail.reads), Ok(window(vec![msg("m0", "user")], newer, 1, 1, 13)));
    assert_eq!(s.text("m0").map(|t| (t.body.to_string(), t.full, t.revision)), Some(("new head".into(), false, 2)));
}

#[test]
fn a_show_more_whose_content_has_no_text_keeps_the_view_text_and_a_failed_one_can_be_asked_again() {
    let (mut s, _) = carried(vec![cut("head", 900)]);
    s.show_more("m0");
    s.on_item("s", "m0", Err(failure()));
    assert_eq!(item_reads(&s.show_more("m0")), vec!["m0"], "a click asks again at once");
    let step = s.on_item("s", "m0", Ok(ItemText { truncated: true, ..text("m0", 1, "head") }));
    assert!(step.change.touched.is_empty());
    assert_eq!(s.text("m0").map(|t| t.full), Some(false));
}

#[test]
fn a_show_more_answers_the_cut_the_host_keeps_with_its_own_flag() {
    let (mut s, _) = carried(vec![cut("head", 900)]);
    s.show_more("m0");
    let huge = ItemText { content: content(&"x".repeat(1024 * 1024 + 1)), ..text("m0", 1, "head") };
    s.on_item("s", "m0", Ok(huge));
    assert_eq!(s.text("m0").map(|t| (t.full, t.truncated)), Some((true, true)));
}

#[test]
fn the_text_a_window_left_out_is_read_when_its_row_comes_near_the_view_and_not_before() {
    let mut messages = vec![message("kept"); 300];
    messages[0] = left_out();
    messages[1] = left_out();
    let (mut s, step) = carried(messages);
    // The view is at the tail until it says otherwise: the left-out items are far from it.
    assert!(item_reads(&step.reads).is_empty());
    assert_eq!(s.text("m0").map(|t| t.revision), None);
    assert_eq!(s.item("m0").and_then(|i| i.message.as_deref()).map(|m| m.placeholder.as_str()), Some("Loading"));
    let mut asked = item_reads(&s.viewport(0, 0));
    asked.sort();
    assert_eq!(asked, vec!["m0", "m1"]);
    s.on_item("s", "m0", Ok(text("m0", 1, "read")));
    assert_eq!(s.text("m0").map(|t| t.body.to_string()), Some("read".into()));
    assert!(item_reads(&s.viewport(1, 0)).iter().all(|id| id != "m0"), "read once per revision");
}

#[test]
fn a_locked_message_holds_no_text_is_not_read_and_the_lock_is_known() {
    let (mut s, _) = carried(vec![message("kept")]);
    let locked = TranscriptMessageText { locked: true, placeholder: "Locked".into(), ..Default::default() };
    let tail = s.on_live("s", Live::State);
    let step = s.on_window("s", tag(&tail.reads), Ok(window(vec![msg("m0", "user")], vec![carrying("m0", 1, 1, locked)], 1, 1, 12)));
    assert!(s.text("m0").is_none() && s.locked());
    assert!(item_reads(&step.reads).is_empty() && item_reads(&s.viewport(0, 0)).is_empty());
    assert_eq!(step.change.touched, vec!["m0".to_owned()]);
    // The next window that is not locked brings the text back and ends the lock.
    let tail = s.on_live("s", Live::State);
    s.on_window("s", tag(&tail.reads), Ok(window(vec![msg("m0", "user")], vec![carrying("m0", 1, 1, message("back"))], 1, 1, 13)));
    assert_eq!((s.locked(), s.text("m0").map(|t| t.body.to_string())), (false, Some("back".into())));
}

#[test]
fn a_delta_changes_the_text_a_window_carried_and_no_item_is_read() {
    let (mut s, _) = carried(vec![message("so far")]);
    let step = s.on_live("s", deltas(vec![delta("m0", 1, "so far, and more")]));
    assert!(item_reads(&step.reads).is_empty() && rows_reads(&step.reads).is_empty());
    assert_eq!(s.text("m0").map(|t| (t.body.to_string(), t.delta)), Some(("so far, and more".into(), true)));
    // A window of the streaming item, computed before that delta, does not take the text back.
    let tail = s.on_live("s", Live::State);
    let streaming = TranscriptMessageText { streaming: true, ..message("so far") };
    s.on_window("s", tag(&tail.reads), Ok(window(vec![msg("m0", "user")], vec![carrying("m0", 1, 1, streaming)], 1, 1, 12)));
    assert_eq!(s.text("m0").map(|t| t.body.to_string()), Some("so far, and more".into()));
    // The durable text of the same revision settles it.
    let tail = s.on_live("s", Live::State);
    s.on_window(
        "s",
        tag(&tail.reads),
        Ok(window(vec![msg("m0", "user")], vec![carrying("m0", 1, 1, message("so far, and more"))], 1, 1, 13)),
    );
    assert_eq!(s.text("m0").map(|t| (t.body.to_string(), t.delta)), Some(("so far, and more".into(), false)));
}

#[test]
fn a_delta_for_an_item_no_window_names_still_asks_for_one_tail_read_however_many_follow() {
    let (mut s, _) = carried(vec![message("a")]);
    let first = s.on_live("s", deltas(vec![delta("new", 1, "x")]));
    assert_eq!(rows_reads(&first.reads), vec![RowsRequest::from(1)]);
    for n in 0..5 {
        let more = s.on_live("s", deltas(vec![delta("new", 1, &"x".repeat(n + 2))]));
        assert!(more.reads.is_empty(), "{:?}", more.reads);
    }
    // The window that names it carries its streaming text, which waits behind the latest delta of the same revision.
    let streaming = TranscriptMessageText { streaming: true, ..message("x") };
    let rows = vec![msg("m0", "user"), msg("new", "assistant")];
    s.on_window("s", tag(&first.reads), Ok(window(rows, vec![carrying("new", 0, 1, streaming)], 1, 1, 12)));
    assert_eq!(s.text("new").map(|t| t.body.len()), Some(6));
}

#[test]
fn a_lock_drops_every_text_held_not_only_those_of_the_window_that_said_so() {
    let (mut s, _) = carried(vec![message("a"), message("b")]);
    s.on_live("s", deltas(vec![delta("m1", 1, "streamed")]));
    assert!(s.text("m0").is_some() && s.text("m1").is_some());
    s.on_live("s", Live::Deltas { items: vec![], content_locked: true });
    assert!(s.locked() && s.text("m0").is_none() && s.text("m1").is_none());
    assert_eq!(s.text_bytes, 0);
}

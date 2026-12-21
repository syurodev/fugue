//! Reasoning rows that open to their text (FUG-552): the text of a thought is held like a message's, read only while
//! the thought is open, and its open state is the user's choice over the host's `open_by_default`.

use fugue_hostlink::pb::transcript::{transcript_row_spec::Detail, TranscriptMessageText, TranscriptReasoningRow};

use super::*;

fn thought(opens: bool, redacted: bool, open_by_default: bool) -> TranscriptRowSpec {
    let r = TranscriptReasoningRow { label: "Thought".into(), opens, redacted, open_by_default };
    TranscriptRowSpec { detail: Some(Detail::Reasoning(r)), ..Default::default() }
}

fn with_thought(id: &str, sequence: u64, spec: TranscriptRowSpec, m: Option<TranscriptMessageText>) -> TranscriptRowItem {
    TranscriptRowItem { spec: Some(spec), message: m, ..item(id, sequence, 1) }
}

fn message(body: &str) -> TranscriptMessageText {
    TranscriptMessageText { text: body.into(), ..Default::default() }
}

fn deferred() -> TranscriptMessageText {
    TranscriptMessageText { text_deferred: true, ..Default::default() }
}

/// A session of one thought `t` of this kind and a user message before it.
fn session(spec: TranscriptRowSpec, m: Option<TranscriptMessageText>) -> (RowsState, Step) {
    let mut s = RowsState::default();
    let first = s.select(Some("s".into()));
    let rows = vec![msg("u", "user"), msg("t", "reasoning")];
    let items = vec![item("u", 1, 1), with_thought("t", 2, spec, m)];
    let step = s.on_window("s", tag(&first.reads), Ok(window(rows, items, 1, 2, 7)));
    (s, step)
}

#[test]
fn a_closed_thought_whose_text_was_left_out_is_not_read_until_it_is_opened() {
    let (mut s, step) = session(thought(true, false, false), Some(deferred()));
    assert!(item_reads(&step.reads).iter().all(|id| id != "t"), "{:?}", step.reads);
    assert!(item_reads(&s.viewport(0, 0)).iter().all(|id| id != "t"));
    assert!(!s.thought_is_open("t"));
    let key = RowsState::thought_toggle_key("t");
    let reads = s.toggle(&key, false);
    assert!(s.thought_is_open("t"));
    assert_eq!(item_reads(&reads), vec!["t"]);
    s.on_item("s", "t", Ok(text("t", 1, "pondering")));
    assert_eq!(s.text("t").map(|t| t.body.to_string()), Some("pondering".into()));
}

#[test]
fn a_streaming_thought_is_open_and_read_without_a_click() {
    let (s, step) = session(thought(true, false, true), Some(deferred()));
    assert!(s.thought_is_open("t"));
    assert!(item_reads(&step.reads).contains(&"t".to_owned()));
}

#[test]
fn a_redacted_thought_or_one_with_no_text_never_opens_and_is_never_read() {
    for spec in [thought(false, true, true), thought(false, false, true)] {
        let (mut s, step) = session(spec, Some(deferred()));
        assert!(!s.thought_is_open("t"));
        assert!(item_reads(&step.reads).iter().all(|id| id != "t"));
        s.toggle(&RowsState::thought_toggle_key("t"), false);
        assert!(!s.thought_is_open("t"), "a click cannot open what has no text");
    }
}

#[test]
fn the_user_choice_outlives_the_host_default_and_ends_with_the_session() {
    let (mut s, _) = session(thought(true, false, true), Some(message("so far")));
    let key = RowsState::thought_toggle_key("t");
    // Streaming opens it; the user closes it; the host default turning false later changes nothing.
    s.toggle(&key, true);
    assert!(!s.thought_is_open("t"));
    let tail = s.on_live("s", Live::State);
    s.on_window(
        "s",
        tag(&tail.reads),
        Ok(window(vec![msg("t", "reasoning")], vec![with_thought("t", 2, thought(true, false, true), None)], 2, 2, 8)),
    );
    assert!(!s.thought_is_open("t"));
    // A thought the user opened stays open once streaming ends; one never touched closes.
    let (mut s, _) = session(thought(true, false, false), Some(message("done")));
    s.toggle(&key, false);
    let tail = s.on_live("s", Live::State);
    s.on_window(
        "s",
        tag(&tail.reads),
        Ok(window(vec![msg("t", "reasoning")], vec![with_thought("t", 2, thought(true, false, false), None)], 2, 2, 8)),
    );
    assert!(s.thought_is_open("t"));
    // The same item in another session's window, closed by the host: the old choice does not come along.
    let first = s.select(Some("other".into()));
    let rows = vec![msg("t", "reasoning")];
    s.on_window(
        "other",
        tag(&first.reads),
        Ok(window(rows, vec![with_thought("t", 2, thought(true, false, false), Some(message("done")))], 2, 2, 8)),
    );
    assert!(!s.thought_is_open("t"), "the state is dropped on a session switch");
}

#[test]
fn a_reasoning_delta_changes_its_text_and_a_reasoning_entry_sets_it() {
    let (mut s, _) = session(thought(true, false, true), Some(message("so far")));
    let d = Delta { item_id: "t".into(), base_revision: 1, kind: TranscriptKind::Reasoning, text: "so far, more".into(), truncated: false };
    let step = s.on_live("s", Live::Deltas { items: vec![d], content_locked: false });
    assert_eq!(step.change.touched, vec!["t".to_owned()]);
    assert_eq!(s.text("t").map(|t| (t.body.to_string(), t.delta)), Some(("so far, more".into(), true)));
    let view = fugue_hostlink::pb::transcript::TranscriptView { text: "durable".into(), ..Default::default() };
    let entry = Entry {
        item_id: "t".into(),
        kind: TranscriptKind::Reasoning,
        sequence: 2,
        revision: 2,
        metadata: Default::default(),
        view,
        content_locked: false,
    };
    assert_eq!(s.entry_texts(vec![entry]), vec!["t".to_owned()]);
    assert_eq!(s.text("t").map(|t| t.body.to_string()), Some("durable".into()));
}

#[test]
fn a_delta_of_a_closed_thought_is_held_but_touches_nothing_and_an_open_one_touches_its_row() {
    let (mut s, _) = session(thought(true, false, false), Some(message("so far")));
    let d =
        |text: &str| Delta { item_id: "t".into(), base_revision: 1, kind: TranscriptKind::Reasoning, text: text.into(), truncated: false };
    let step = s.on_live("s", Live::Deltas { items: vec![d("so far, more")], content_locked: false });
    assert!(step.change.touched.is_empty());
    assert_eq!(s.text("t").map(|t| t.body.to_string()), Some("so far, more".into()));
    s.toggle(&RowsState::thought_toggle_key("t"), false);
    let step = s.on_live("s", Live::Deltas { items: vec![d("so far, more still")], content_locked: false });
    assert_eq!(step.change.touched, vec!["t".to_owned()]);
}

#[test]
fn a_redacted_thought_holds_no_text_whether_it_arrives_before_or_after_the_spec() {
    let (mut s, _) = session(thought(true, false, true), Some(message("so far")));
    assert!(s.text("t").is_some());
    // The spec turns redacted: what was held goes.
    let tail = s.on_live("s", Live::State);
    let redacted = with_thought("t", 2, thought(false, true, false), None);
    let step = s.on_window(
        "s",
        tag(&tail.reads),
        Ok(window(vec![msg("t", "reasoning")], vec![TranscriptRowItem { revision: 2, ..redacted }], 2, 2, 8)),
    );
    assert!(s.text("t").is_none());
    assert_eq!(step.change.touched, vec!["t".to_owned()]);
    // A delta or an entry that comes after is not held.
    let d = Delta { item_id: "t".into(), base_revision: 2, kind: TranscriptKind::Reasoning, text: "secret".into(), truncated: false };
    s.on_live("s", Live::Deltas { items: vec![d], content_locked: false });
    let entry = Entry {
        item_id: "t".into(),
        kind: TranscriptKind::Reasoning,
        sequence: 2,
        revision: 3,
        metadata: Default::default(),
        view: fugue_hostlink::pb::transcript::TranscriptView { text: "secret".into(), ..Default::default() },
        content_locked: false,
    };
    assert!(s.entry_texts(vec![entry]).is_empty());
    assert!(s.text("t").is_none());
}

#[test]
fn opening_a_thought_asks_again_after_a_failed_read() {
    let (mut s, _) = session(thought(true, false, false), Some(deferred()));
    let key = RowsState::thought_toggle_key("t");
    assert_eq!(item_reads(&s.toggle(&key, false)), vec!["t"]);
    s.on_item("s", "t", Err(failure()));
    assert!(item_reads(&s.toggle(&key, false)).is_empty(), "closing asks for nothing");
    assert_eq!(item_reads(&s.toggle(&key, false)), vec!["t"], "reopening retries");
}

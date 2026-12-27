//! The blocks still open when a stream ends, and what a closing session still reads for them.

use fugue_transcript::{Content, Item, Metadata};
use serde_json::{json, Value};

use super::normalizer;
use crate::Normalizer;

fn line(value: &Value) -> Vec<u8> {
    value.to_string().into_bytes()
}

fn feed(n: &mut Normalizer, value: &Value) -> Vec<Item> {
    n.normalize(&line(value)).unwrap().records
}

fn event(event: Value) -> Value {
    json!({"type":"stream_event","api_message_id":"m1","event":event})
}

fn start(index: i64, kind: &str) -> Value {
    event(json!({"type":"content_block_start","index":index,"content_block":{"type":kind}}))
}

fn delta(index: i64, kind: &str, text: &str) -> Value {
    event(json!({"type":"content_block_delta","index":index,"delta":{"type":format!("{kind}_delta"),kind:text}}))
}

fn frame(kind: &str, text: &str, aborted: bool) -> Value {
    let mut frame = json!({"type":"assistant","uuid":"a1","message":{"id":"m1","role":"assistant",
        "model":"claude-opus-4-9","content":[{"type":kind,kind:text}]}});
    if aborted {
        frame["aborted"] = json!(true);
    }
    frame
}

/// The events that end a block, its message and the lead's turn.
fn ends() -> [Value; 3] {
    [
        event(json!({"type":"content_block_stop","index":0})),
        event(json!({"type":"message_stop"})),
        json!({"type":"result","subtype":"success","is_error":false,"result":"ok","session_id":"s"}),
    ]
}

/// `(text, cut off)` of each item.
fn said(items: &[Item]) -> Vec<(String, bool)> {
    let one = |item: &Item| match (&item.metadata, &item.content) {
        (Some(Metadata::AssistantMessage(meta)), Some(Content::AssistantMessage(content))) => (content.text.clone(), meta.cut_off),
        (Some(Metadata::Reasoning(meta)), Some(Content::Reasoning(content))) => (content.text.clone(), meta.cut_off),
        _ => (format!("another item: {}", item.id), false),
    };
    items.iter().map(one).collect()
}

fn cut(text: &str) -> (String, bool) {
    (text.to_owned(), true)
}

/// A turn whose text block has streamed "hel".
fn streaming() -> Normalizer {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    feed(&mut n, &event(json!({"type":"message_start","message":{"id":"m1","model":"claude-opus-4-9"}})));
    feed(&mut n, &start(0, "text"));
    feed(&mut n, &delta(0, "text", "hel"));
    n
}

#[test]
fn a_block_open_at_the_end_is_an_answer_marked_as_cut_off() {
    let mut n = streaming();
    let records = n.finish().records;
    assert_eq!(said(&records), [cut("hel")]);
    let item = &records[0];
    assert_eq!((item.id.as_str(), item.turn_id.as_str()), ("m1-text-1", "turn-1"));
    assert!(matches!(&item.metadata, Some(Metadata::AssistantMessage(meta)) if meta.model_id == "claude-opus-4-9"));
    item.validate().unwrap();
    assert!(n.finish().records.is_empty(), "once");
}

#[test]
fn the_clis_frame_and_the_stream_make_one_answer_in_any_order() {
    // The frame before the events that end the block, and after them.
    for frame_first in [true, false] {
        let mut n = streaming();
        n.close();
        let mut lines = ends().to_vec();
        lines.insert(if frame_first { 0 } else { lines.len() }, frame("text", "hello wo", true));
        lines.iter().for_each(|value| n.normalize_closing(&line(value)));
        assert_eq!(said(&n.finish().records), [cut("hello wo")], "{frame_first}");
        // A frame after the end of the stream adds nothing.
        n.normalize_closing(&line(&frame("text", "hello world", true)));
        assert!(n.finish().records.is_empty(), "{frame_first}");
    }
}

#[test]
fn a_block_the_cli_gives_whole_is_not_marked() {
    let mut n = streaming();
    n.normalize_closing(&line(&frame("text", "hello", false)));
    assert_eq!(said(&n.finish().records), [("hello".to_owned(), false)]);
}

#[test]
fn a_frame_of_no_open_block_and_an_empty_block_store_nothing() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    n.normalize_closing(&line(&frame("text", "never streamed", true)));
    assert!(n.finish().records.is_empty());
    feed(&mut n, &start(0, "text"));
    feed(&mut n, &start(1, "thinking"));
    n.normalize_closing(&line(&frame("text", "", true)));
    assert!(n.finish().records.is_empty());
}

#[test]
fn a_recorded_block_is_not_kept_again_and_a_stop_marks_nothing() {
    let mut n = streaming();
    // As a stop of the turn: the frame comes while the session goes on.
    let records = feed(&mut n, &frame("text", "hello wo", true));
    assert_eq!(said(&records), [("hello wo".to_owned(), false)]);
    assert_eq!(records[0].id, "m1-text-1");
    assert!(n.finish().records.is_empty());
}

#[test]
fn a_closing_session_starts_nothing() {
    let mut n = streaming();
    n.close();
    let tool = json!({"type":"assistant","uuid":"a2","message":{"id":"m2","role":"assistant",
        "content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{}}]}});
    let ask = json!({"type":"control_request","request_id":"cli-1",
        "request":{"subtype":"can_use_tool","tool_name":"Bash","input":{}}});
    let second = [start(1, "text"), delta(1, "text", "more"), delta(0, "text", "lo")];
    [tool, ask].iter().chain(&second).for_each(|value| n.normalize_closing(&line(value)));
    assert_eq!(n.pending_requests(), (0, 0));
    assert_eq!(said(&n.finish().records), [cut("hello")]);
}

#[test]
fn a_thought_and_a_subagents_text_are_kept_in_the_order_they_started() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    feed(
        &mut n,
        &json!({"type":"assistant","uuid":"a1","message":{"id":"m0","role":"assistant",
            "content":[{"type":"tool_use","id":"toolu_a","name":"Agent","input":{"description":"look","prompt":"p"}}]}}),
    );
    let mut nested = [start(0, "text"), delta(0, "text", "looking")];
    for value in &mut nested {
        value["api_message_id"] = json!("m-sub");
        value["parent_tool_use_id"] = json!("toolu_a");
        let told = n.normalize(&line(value)).unwrap();
        assert!(told.partial.is_none(), "a subagent's text does not show while it streams");
    }
    feed(&mut n, &start(0, "thinking"));
    feed(&mut n, &delta(0, "thinking", "hm"));
    // The lead's turn ends; the subagent goes on.
    feed(&mut n, &ends()[2]);
    let records = n.finish().records;
    assert_eq!(said(&records), [cut("looking")]);
    assert_eq!(records[0].turn_id, "turn-1");
    assert!(matches!(&records[0].metadata, Some(Metadata::AssistantMessage(meta)) if meta.task_id == "toolu_a"));

    let mut n = streaming();
    feed(&mut n, &start(1, "thinking"));
    feed(&mut n, &delta(1, "thinking", "hm"));
    assert_eq!(said(&n.finish().records), [cut("hel"), cut("hm")]);
}

#[test]
fn text_that_streams_with_no_turn_open_gets_a_turn_of_its_own() {
    const UUID: &str = "01a2b54b-a10d-7703-a1a5-1f9bd3e7263b";
    let mut n = streaming();
    feed(&mut n, &ends()[2]);
    let mut opened = start(0, "text");
    opened["uuid"] = json!(UUID);
    feed(&mut n, &opened);
    feed(&mut n, &delta(0, "text", "later"));
    let records = n.finish().records;
    // The store takes a vendor turn only under a UUID.
    assert_eq!((records[0].turn_id.clone(), said(&records)), (format!("vendor-{UUID}"), vec![cut("later")]));
}

/// A turn that started the subagent call `toolu_a`, in the background or not, and has ended.
fn launched(background: bool) -> Normalizer {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    let input = json!({"subagent_type":"general-purpose","description":"slow job","prompt":"list the files"});
    let call = json!([{"type":"tool_use","id":"toolu_a","name":"Agent","input":input}]);
    feed(&mut n, &json!({"type":"assistant","message":{"id":"msg-lead","content":call}}));
    feed(
        &mut n,
        &json!({"type":"system","subtype":"task_started","tool_use_id":"toolu_a","task_id":"agent-1",
        "description":"slow job","is_backgrounded":background}),
    );
    feed(&mut n, &ends()[2]);
    n
}

fn of_subagent(mut value: Value) -> Value {
    value["parent_tool_use_id"] = json!("toolu_a");
    value
}

#[test]
fn a_block_a_background_subagent_starts_after_the_turn_is_kept_under_it() {
    let mut n = launched(true);
    feed(&mut n, &of_subagent(start(0, "text")));
    feed(&mut n, &of_subagent(delta(0, "text", "under")));
    let records = n.finish().records;
    assert_eq!((records[0].turn_id.as_str(), said(&records)), ("turn-1", vec![cut("under")]));
}

#[test]
fn a_run_that_ended_with_the_turn_has_neither_frames_nor_blocks_kept() {
    let mut n = launched(false);
    assert!(feed(&mut n, &of_subagent(frame("text", "whole", false))).is_empty());
    feed(&mut n, &of_subagent(start(0, "text")));
    feed(&mut n, &of_subagent(delta(0, "text", "under")));
    assert!(n.finish().records.is_empty());
}

#[test]
fn a_locked_vault_leaves_no_text_and_the_ids_still_count() {
    let mut n = streaming();
    n.hold_text(false);
    feed(&mut n, &start(1, "text"));
    assert!(n.normalize(&line(&delta(1, "text", "secret"))).unwrap().partial.is_none());
    assert!(n.finish().records.is_empty());
    n.hold_text(true);
    feed(&mut n, &start(2, "text"));
    feed(&mut n, &delta(2, "text", "after"));
    let records = n.finish().records;
    assert_eq!((records[0].id.as_str(), said(&records)), ("m1-text-3", vec![cut("after")]));
}

#[test]
fn a_block_is_at_most_a_mebibyte() {
    let mut n = streaming();
    n.normalize_closing(&line(&frame("text", &"x".repeat((1 << 20) + 1), true)));
    assert_eq!(said(&n.finish().records)[0].0.len(), 1 << 20);
}

#[test]
fn the_clis_own_text_keeps_within_what_streamed_blocks_may_hold() {
    let mut n = normalizer();
    let of = |message: &str, mut value: Value| {
        value["api_message_id"] = json!(message);
        value
    };
    for i in 0..9 {
        let id = format!("m{i}");
        feed(&mut n, &of(&id, start(0, "text")));
        feed(&mut n, &of(&id, delta(0, "text", "x")));
    }
    for i in 0..9 {
        let mut whole = frame("text", &"x".repeat(1 << 20), false);
        whole["message"]["id"] = json!(format!("m{i}"));
        n.normalize_closing(&line(&whole));
    }
    let told = said(&n.finish().records);
    assert_eq!(told.iter().map(|(text, _)| text.len()).sum::<usize>(), 8 << 20);
    // The two that found too little room are not told as whole.
    assert_eq!(told.iter().filter(|(_, cut)| *cut).count(), 2);
}

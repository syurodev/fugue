//! What Claude says while no turn is open (FUG-674).

use fugue_transcript::{validate_update, Content, Item, Kind, Metadata};
use fugue_vendor_contract::Observation;
use serde_json::{json, Value};

use super::normalizer;
use crate::Normalizer;

/// The uuid of the frame that opens the vendor's next turn, and that turn.
pub(super) const FRAME: &str = "aaaaaaaa-0000-4000-8000-000000000001";
pub(super) const NEXT: &str = "vendor-aaaaaaaa-0000-4000-8000-000000000001";

/// Every update names a stored item: one with a turn.
pub(super) fn feed(n: &mut Normalizer, frame: &Value) -> Observation {
    let observation = n.normalize(frame.to_string().as_bytes()).unwrap();
    observation.records.iter().for_each(|record| record.validate().unwrap());
    for update in &observation.updates {
        validate_update(&update.before, &update.after).unwrap();
        assert!(!update.before.turn_id.is_empty(), "{:?}", update.before);
    }
    observation
}

/// Feeds a frame of which nothing may be stored yet.
pub(super) fn held(n: &mut Normalizer, frame: &Value) {
    let observation = feed(n, frame);
    assert!(observation.records.is_empty() && observation.updates.is_empty(), "{frame}: {observation:?}");
}

pub(super) fn result() -> Value {
    json!({"type":"result","subtype":"success","uuid":"r","usage":{}})
}

pub(super) fn ended() -> Normalizer {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    feed(&mut n, &result());
    n
}

pub(super) fn answer() -> Value {
    json!({"type":"assistant","uuid":FRAME,"message":{"id":"msg-1","content":[{"type":"text","text":"back"}]}})
}

pub(super) fn system(subtype: &str, uuid: &str, mut more: Value) -> Value {
    more["type"] = json!("system");
    more["subtype"] = json!(subtype);
    more["uuid"] = json!(uuid);
    more
}

pub(super) fn status(uuid: &str) -> Value {
    system("status", uuid, json!({"status":"compacting"}))
}

pub(super) fn boundary() -> Value {
    system("compact_boundary", "b", json!({"compact_metadata":{"pre_tokens":5}}))
}

pub(super) fn synthetic(uuid: &str, text: &str) -> Value {
    json!({"type":"user","uuid":uuid,"isSynthetic":true,"message":{"role":"user","content":text}})
}

pub(super) fn retry(uuid: &str) -> Value {
    system("api_retry", uuid, json!({"error":"overloaded","error_status":529}))
}

pub(super) fn text(item: &Item) -> &str {
    match &item.content {
        Some(Content::Notice(content)) => &content.text,
        _ => "",
    }
}

fn code(item: &Item) -> &str {
    match &item.metadata {
        Some(Metadata::Notice(metadata)) => &metadata.code,
        _ => "",
    }
}

#[test]
fn a_compaction_between_turns_is_one_row_of_the_next() {
    for users_turn in [false, true] {
        let mut n = ended();
        for frame in [status("c1"), status("c2"), boundary(), synthetic("s", "the summary")] {
            held(&mut n, &frame);
        }
        let (observation, turn) = if users_turn {
            n.begin_turn("turn-2");
            (feed(&mut n, &system("status", "q", json!({"status":"requesting"}))), "turn-2")
        } else {
            (feed(&mut n, &answer()), NEXT)
        };
        let row = &observation.records[0];
        assert_eq!((row.id.as_str(), row.turn_id.as_str(), row.revision), ("notice-c1", turn, 0));
        assert_eq!((code(row), text(row)), ("compacted", "Context compacted (5 tokens before)\n\nthe summary"));
        assert_eq!(observation.records.len(), if users_turn { 1 } else { 2 });
    }
}

#[test]
fn what_waits_takes_its_later_revisions() {
    let mut n = ended();
    let limit = |uuid: &str, used: f64| {
        let window = json!({"utilization":used,"resetsAt":1_900_000_000,"status":"allowed"});
        json!({"type":"rate_limit_event","uuid":uuid,"rate_limit_info":{"unifiedWindows":{"five_hour":window}}})
    };
    for frame in [
        retry("a1"),
        retry("a2"),
        system("informational", "i", json!({"level":"warning","content":"mind this"})),
        system("notification", "n", json!({"text":"a banner"})),
        system("something_new", "u1", json!({})),
        system("something_new", "u2", json!({})),
        limit("l1", 0.1),
        limit("l2", 0.2),
    ] {
        held(&mut n, &frame);
    }
    n.begin_turn("turn-2");
    let released = feed(&mut n, &retry("a3")).records;
    assert!(released.iter().all(|item| item.turn_id == "turn-2" && item.revision == 0), "{released:?}");
    let said: Vec<_> = released.iter().filter(|item| item.kind == Kind::Notice).map(text).collect();
    let retried = "Claude is retrying the request (HTTP 529)";
    assert_eq!(said, [&format!("{retried} \u{d7}3"), "mind this", "a banner", "system/something_new \u{d7}2"]);
    let quota: Vec<_> = released.iter().filter(|item| item.kind == Kind::Quota).map(|item| item.id.as_str()).collect();
    assert_eq!(quota, ["quota-l2-five_hour"], "only the newest figure of a window");
    // Stored now: a repeat revises the row.
    for (frame, count) in [(retry("a4"), 4), (retry("a5"), 5)] {
        let update = feed(&mut n, &frame).updates.remove(0);
        assert_eq!((update.after.turn_id.as_str(), update.after.revision), ("turn-2", count - 3));
        assert_eq!(text(&update.after), format!("{retried} \u{d7}{count}"));
    }
    let again = feed(&mut n, &system("something_new", "u3", json!({}))).updates.remove(0);
    assert_eq!((again.after.turn_id.as_str(), text(&again.after)), ("turn-2", "system/something_new \u{d7}3"));
}

#[test]
fn only_what_follows_a_boundary_is_a_compaction_summary() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    held(&mut n, &synthetic("s1", "written by the CLI"));
    assert_eq!(feed(&mut n, &boundary()).records.len(), 1);
    assert_eq!(feed(&mut n, &synthetic("s2", "the summary")).updates.len(), 1);
    held(&mut n, &synthetic("s3", "written by the CLI"));
    feed(&mut n, &result());
    // The next turn knows nothing of that compaction, nor of one whose summary never came.
    n.begin_turn("turn-2");
    held(&mut n, &synthetic("s4", "written by the CLI"));
    feed(&mut n, &boundary());
    feed(&mut n, &result());
    n.begin_turn("turn-3");
    held(&mut n, &synthetic("s5", "written by the CLI"));
}

#[test]
fn what_waits_is_bounded_and_the_loss_is_told_once() {
    let mut n = ended();
    let told: Vec<Item> =
        (0..1000).flat_map(|i| feed(&mut n, &system("notification", &format!("n{i}"), json!({"text":"banner"}))).records).collect();
    assert_eq!(told.iter().map(|item| (item.id.as_str(), item.turn_id.as_str())).collect::<Vec<_>>(), [("notice-n0", "")]);
    let released = feed(&mut n, &answer()).records;
    assert_eq!((released.len(), released[0].id.as_str()), (257, "notice-n744"));

    // By bytes too: hook outputs are the largest.
    let mut n = ended();
    let output = "o".repeat(60 << 10);
    for i in 0..100 {
        feed(&mut n, &system("hook_response", &format!("h{i}"), json!({"hook_id":format!("h{i}"),"output":output})));
        assert!(n.held()[0] <= 4 << 20, "{:?}", n.held());
    }
}

#[test]
fn the_end_of_the_stream_puts_what_waits_in_the_last_turn() {
    let banner = system("notification", "n", json!({"text":"a banner"}));
    let mut n = ended();
    held(&mut n, &banner);
    let records = n.finish().records;
    assert_eq!(records.iter().map(|item| item.turn_id.as_str()).collect::<Vec<_>>(), ["turn-1"]);
    // With no turn there is no place: one of a kind, for the host to log.
    let mut n = normalizer();
    held(&mut n, &banner);
    held(&mut n, &system("hook_response", "h", json!({"hook_id":"h"})));
    held(&mut n, &system("hook_started", "s", json!({"hook_id":"open"})));
    let records = n.finish().records;
    assert_eq!(records.iter().map(|item| (item.kind, item.turn_id.as_str())).collect::<Vec<_>>(), [(Kind::Notice, "")]);
    assert!(n.finish().records.is_empty(), "once");
}

#[test]
fn a_turn_the_vendor_begins_after_a_resume_is_stored() {
    let call = json!({"type":"assistant","uuid":FRAME,"message":{"id":"msg-1","content":[
        {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"true"}}]}});
    let start = json!({"type":"stream_event","uuid":"e","api_message_id":"msg-1","event":{"type":"message_start","message":{}}});
    let done = json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}});
    let mut n = normalizer();
    held(&mut n, &system("hook_response", "h", json!({"hook_id":"h"})));
    held(&mut n, &start);
    let records = feed(&mut n, &call).records;
    assert_eq!(records.iter().map(|item| (item.id.as_str(), item.turn_id.as_str())).collect::<Vec<_>>(), [("hook-h", NEXT), ("t1", NEXT)]);
    assert_eq!(feed(&mut n, &done).updates[0].after.turn_id, NEXT);
    assert_eq!(feed(&mut n, &result()).turn_end.unwrap().turn_id, NEXT);
    // Output nothing streamed is not the model at work: it opens no turn.
    let mut n = normalizer();
    let records = feed(&mut n, &call).records;
    assert_eq!(records[0].turn_id, "");
}

#[test]
fn a_turn_whose_first_frame_is_its_result_takes_what_waits() {
    let mut n = ended();
    held(&mut n, &system("notification", "n", json!({"text":"a banner"})));
    n.begin_turn("turn-2");
    let failed = json!({"type":"result","subtype":"error_during_execution","is_error":true,"uuid":"r2","usage":{}});
    let observation = feed(&mut n, &failed);
    assert_eq!(observation.turn_end.unwrap().turn_id, "turn-2");
    let records: Vec<_> = observation.records.iter().map(|item| (item.id.as_str(), item.turn_id.as_str())).collect();
    assert_eq!(records, [("notice-n", "turn-2"), ("turn-2-usage", "turn-2")]);
}

#[test]
fn a_synthetic_frame_that_is_no_summary_leaves_the_summary_awaited() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    feed(&mut n, &boundary());
    feed(&mut n, &json!({"type":"user","isSynthetic":true,"message":{"role":"user"}}));
    let observation = feed(&mut n, &synthetic("s", "the summary"));
    let rows: Vec<_> = observation.updates.iter().map(|update| text(&update.after)).collect();
    assert_eq!(rows, ["Context compacted (5 tokens before)\n\nthe summary"]);
}

#[test]
fn an_empty_result_with_no_turn_is_no_notice() {
    // As CLI 2.1.358 sent it, without its figures: two subagents reported before the lead's turn ended.
    let empty = json!({"type":"result","subtype":"success","is_error":false,"num_turns":0,"result":"","uuid":"e","usage":{},
        "origin":{"kind":"task-notification","producer":"session-task"}});
    let mut n = ended();
    held(&mut n, &empty);
    assert_eq!(feed(&mut n, &answer()).records.len(), 1);
    // One that says something, or a failure, stays visible.
    for more in [json!({"num_turns":1}), json!({"result":"said"}), json!({"is_error":true}), json!({"subtype":"error_max_turns"})] {
        let mut frame = empty.clone();
        frame.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let mut n = ended();
        held(&mut n, &frame);
        let records = feed(&mut n, &answer()).records;
        assert_eq!(records.iter().map(text).collect::<Vec<_>>(), ["result", ""], "{more}");
    }
}

/// The blank status the CLI sends once a compaction is over, before the boundary.
fn compact_result(result: &str) -> Value {
    system("status", "cr", json!({"status":null,"compact_result":result}))
}

fn compacting_turn() -> Normalizer {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    assert_eq!(feed(&mut n, &status("c1")).records.len(), 1);
    n
}

#[test]
fn a_compaction_in_the_clis_order_is_one_row() {
    let mut n = compacting_turn();
    let over = feed(&mut n, &compact_result("success"));
    assert!(over.records.is_empty() && over.updates.is_empty(), "{over:?}");
    let bounded = feed(&mut n, &boundary());
    assert!(bounded.records.is_empty(), "{bounded:?}");
    let row = &bounded.updates[0].after;
    assert_eq!((row.id.as_str(), code(row), text(row)), ("notice-c1", "compacted", "Context compacted (5 tokens before)"));
    let summed = feed(&mut n, &synthetic("s", "the summary"));
    assert_eq!(summed.updates[0].after.id, "notice-c1");
    let echo =
        json!({"type":"user","uuid":"e","message":{"role":"user","content":"<local-command-stdout>Compacted </local-command-stdout>"}});
    held(&mut n, &echo);
    let end = feed(&mut n, &result());
    assert!(end.updates.is_empty(), "{end:?}");
}

#[test]
fn a_compaction_that_succeeded_without_a_boundary_ends_with_its_turn_or_the_stream() {
    for stream_ends in [false, true] {
        let mut n = compacting_turn();
        feed(&mut n, &compact_result("success"));
        // What the CLI says next forgets the open status, not the row that waits.
        feed(&mut n, &json!({"type":"user","uuid":"e","isSynthetic":true,"message":{"role":"user","content":"a note"}}));
        let end = if stream_ends { n.finish() } else { feed(&mut n, &result()) };
        let row = &end.updates[0].after;
        assert_eq!((row.id.as_str(), code(row), text(row)), ("notice-c1", "compacted", "Context compacted"));
    }
}

#[test]
fn a_compaction_that_failed_says_so_at_once() {
    let mut n = compacting_turn();
    let over = feed(&mut n, &compact_result("failed"));
    let row = &over.updates[0].after;
    assert_eq!((row.id.as_str(), code(row), text(row)), ("notice-c1", "compact_failed", "Compaction did not finish"));
    assert!(feed(&mut n, &result()).updates.is_empty());
}

#[test]
fn a_command_the_cli_refuses_is_a_notice_and_no_reply_of_claude() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    let refusal = json!({"type":"assistant","uuid":"a","local_command_outcome":{"kind":"failed"},
        "message":{"id":"msg-r","model":"<synthetic>","content":[{"type":"text","text":"Error: No messages to compact"}]}});
    let seen = feed(&mut n, &refusal);
    assert_eq!(seen.records.len(), 1);
    let row = &seen.records[0];
    assert_eq!((row.kind, code(row), text(row)), (Kind::Notice, "local_command_failed", "Error: No messages to compact"));
}

/// The CLI's answer to a `/compact` that failed: the reason once more, as an answer of no model.
fn compact_answer(source: &str) -> Value {
    json!({"type":"assistant","uuid":"ans","local_command_source":format!("<local-command-stdout>{source}</local-command-stdout>"),
        "message":{"id":"msg-c","model":"<synthetic>","content":[{"type":"text","text":source}]}})
}

#[test]
fn a_failed_compaction_is_one_row_with_its_reason() {
    for (error, answer, shown) in [
        ("API Error: Request was aborted.", "Compaction canceled.", "Compaction stopped."),
        ("Not enough messages to compact.", "Not enough messages to compact.", "Not enough messages to compact."),
    ] {
        let mut n = compacting_turn();
        let mut failed = compact_result("failed");
        failed["compact_error"] = json!(error);
        let over = feed(&mut n, &failed);
        let row = &over.updates[0].after;
        assert_eq!((code(row), text(row)), ("compact_failed", shown));
        held(&mut n, &compact_answer(answer));
        assert!(feed(&mut n, &result()).updates.is_empty());
    }
    // Another command's answer is shown as it was.
    let mut n = compacting_turn();
    feed(&mut n, &compact_result("failed"));
    feed(&mut n, &result());
    n.begin_turn("turn-2");
    assert_eq!(feed(&mut n, &compact_answer("Context usage")).records[0].kind, Kind::AssistantMessage);
}

#[test]
fn a_clear_is_recorded_as_the_reset_a_compaction_counts_from() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    let reset = json!({"type":"conversation_reset","new_conversation_id":"c-2","uuid":"c-2","trigger":"clear"});
    let seen = feed(&mut n, &reset);
    assert_eq!(code(&seen.records[0]), "conversation_reset");
}

#[test]
fn an_open_compaction_outlives_output_and_ends_with_its_turn() {
    let echo =
        json!({"type":"user","uuid":"u","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}});
    let requesting = system("status", "rq", json!({"status":"requesting"}));
    let mut n = compacting_turn();
    for frame in [echo.clone(), requesting] {
        held(&mut n, &frame);
    }
    feed(&mut n, &answer_block());
    let end = feed(&mut n, &result());
    let row = &end.updates[0].after;
    assert_eq!((row.id.as_str(), code(row), text(row)), ("notice-c1", "compact_failed", "Compaction did not finish"));
    // The boundary after other output still finds its row.
    let mut n = compacting_turn();
    held(&mut n, &echo);
    let bounded = feed(&mut n, &boundary());
    assert_eq!((bounded.records.len(), bounded.updates[0].after.id.as_str()), (0, "notice-c1"));
}

fn answer_block() -> Value {
    json!({"type":"assistant","uuid":"a","message":{"id":"msg-a","content":[{"type":"text","text":"going on"}]}})
}

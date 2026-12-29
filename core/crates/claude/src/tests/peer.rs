//! What another agent sends to the session (FUG-677). The frames have the form recorded from CLI 2.1.358 in auto mode;
//! ids and words are made up.

use std::sync::Arc;

use fugue_transcript::{Content, Item, Kind, Metadata};
use fugue_vendor_contract::Observation;
use serde_json::{json, Value};

use super::between_turns::{boundary, feed, held, result, synthetic};
use super::normalizer;
use super::security::{Mask, SECRET};
use crate::limits::MAX_RESUMABLE_RESULT;
use crate::Normalizer;

const AGENT: &str = "a0000000000000001";
/// What the CLI's session record holds in place of the report in a task notification.
const PLACEHOLDER: &str = "This agent's report was delivered to you as a message.";

/// A turn with a background run `toolu_1` of the task [`AGENT`].
fn launched(mut n: Normalizer) -> Normalizer {
    n.begin_turn("turn-1");
    let input = json!({"subagent_type":"general-purpose","description":"slow job","prompt":"list the files"});
    let call = json!([{"type":"tool_use","id":"toolu_1","name":"Agent","input":input}]);
    feed(&mut n, &json!({"type":"assistant","message":{"id":"msg-1","content":call}}));
    let started = json!({"type":"system","subtype":"task_started","tool_use_id":"toolu_1","task_id":AGENT,
        "description":"slow job","is_backgrounded":true});
    feed(&mut n, &started);
    n
}

/// The frame of a hand-back: the content is the CLI's own wrapping of the report.
fn handback(uuid: &str, task: &str, report: &str) -> Value {
    let body = format!("[Subagent hand-back] The text below is the final report of a subagent. The report follows:\n  {report}");
    let mut frame = synthetic(uuid, &format!("Another Claude session sent a message:\n<agent-message from=\"{task}\">\n{body}"));
    frame["isReplay"] = json!(true);
    frame["parent_tool_use_id"] = Value::Null;
    frame["origin"] = json!({"kind":"peer","from":task,"senderTaskId":task,"name":"general-purpose","body":body,
        "handback":true,"handbackReportText":report,"handbackToolUseId":"toolu_hb"});
    frame
}

fn message(uuid: &str, task: &str, words: &str) -> Value {
    let mut frame = synthetic(uuid, &format!("Another Claude session sent a message:\n{words}"));
    frame["origin"] = json!({"kind":"peer","from":task,"senderTaskId":task,"name":"general-purpose","body":words});
    frame
}

/// The completed notification of auto mode, whose summary does not hold the report.
fn notified(report: Value) -> Value {
    let mut frame = json!({"type":"system","subtype":"task_notification","tool_use_id":"toolu_1","task_id":AGENT,
        "status":"completed","summary":PLACEHOLDER,"handback":"send"});
    frame["handback_report"] = report;
    frame
}

fn only(observation: &Observation) -> &Item {
    assert_eq!(observation.records.len(), 1, "{observation:?}");
    assert!(observation.updates.is_empty() && observation.turn_end.is_none());
    let item = &observation.records[0];
    // Never a message of the user, never the compaction's summary.
    assert_eq!(item.kind, Kind::Notice);
    item
}

/// `(code, run, sender, text)`.
fn said(item: &Item) -> (&str, &str, &str, &str) {
    let (Some(Metadata::Notice(meta)), Some(Content::Notice(content))) = (&item.metadata, &item.content) else { panic!("{item:?}") };
    (&meta.code, &meta.run, &content.sender, &content.text)
}

fn result_of(observation: &Observation) -> &str {
    let Some(Content::Subagent(content)) = &observation.updates[0].after.content else { panic!("{observation:?}") };
    &content.result
}

#[test]
fn a_hand_back_is_a_row_of_its_own_with_the_report_alone() {
    let mut n = launched(normalizer());
    let observation = feed(&mut n, &handback("p1", AGENT, "RED"));
    let item = only(&observation);
    assert_eq!(said(item), ("subagent_report", "toolu_1", "general-purpose \u{b7} slow job", "RED"));
    assert_eq!(item.turn_id, "turn-1");
    assert!(observation.diagnostics.is_empty(), "{observation:?}");
    // The same frame again is the same row, which the store holds once.
    held(&mut n, &handback("p1", AGENT, "RED"));
}

#[test]
fn a_message_of_an_agent_is_a_row_and_an_unknown_sender_has_no_run() {
    let mut n = launched(normalizer());
    let observation = feed(&mut n, &message("m1", AGENT, "HELLO"));
    assert_eq!(said(only(&observation)), ("agent_message", "toolu_1", "general-purpose \u{b7} slow job", "HELLO"));
    let other = feed(&mut n, &message("m2", "a-stranger", "HELLO"));
    assert_eq!(said(only(&other)), ("agent_message", "", "general-purpose", "HELLO"));
    // A second run at once: each report names its own.
    let started = json!({"type":"system","subtype":"task_started","tool_use_id":"toolu_2","task_id":"a2"});
    let call = json!([{"type":"tool_use","id":"toolu_2","name":"Agent","input":{"description":"other job"}}]);
    feed(&mut n, &json!({"type":"assistant","message":{"id":"msg-2","content":call}}));
    feed(&mut n, &started);
    assert_eq!(said(only(&feed(&mut n, &handback("p2", "a2", "two")))).1, "toolu_2");
    assert_eq!(said(only(&feed(&mut n, &handback("p3", AGENT, "one")))).1, "toolu_1");
}

#[test]
fn a_peer_frame_does_not_take_the_place_of_a_compaction_summary() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    feed(&mut n, &boundary());
    assert_eq!(said(only(&feed(&mut n, &message("m1", AGENT, "HELLO")))).0, "agent_message");
    // The summary is still awaited: it revises the compaction's row.
    let summed = feed(&mut n, &synthetic("s", "the summary"));
    let Some(Content::Notice(content)) = &summed.updates[0].after.content else { panic!("{summed:?}") };
    assert!(content.text.contains("the summary"), "{content:?}");
}

#[test]
fn a_peer_frame_between_turns_stands_ahead_of_the_turn_it_begins() {
    let mut n = launched(normalizer());
    feed(&mut n, &result());
    held(&mut n, &handback("p1", AGENT, "RED"));
    let answer = json!({"type":"assistant","uuid":"aaaaaaaa-0000-4000-8000-000000000001",
        "message":{"id":"msg-9","content":[{"type":"text","text":"the subagent says RED"}]}});
    let observation = feed(&mut n, &answer);
    let first = &observation.records[0];
    assert_eq!(said(first).3, "RED");
    assert_eq!(first.turn_id, "vendor-aaaaaaaa-0000-4000-8000-000000000001");
    assert_eq!(observation.records[1].kind, Kind::AssistantMessage);
}

#[test]
fn the_text_is_bounded_masked_before_it_is_cut_and_holds_no_control_characters() {
    let mut n = Normalizer::new("session-1", Arc::new(Mask));
    n.begin_turn("turn-1");
    let observation = feed(&mut n, &message("m0", AGENT, "  "));
    assert_eq!(said(only(&observation)).3, "");
    let observation = feed(&mut n, &message("m1", AGENT, "a\u{1b}[31m\u{202e}b"));
    assert_eq!(said(only(&observation)).3, "a[31mb");
    let long = format!("{}{SECRET}{}", "x".repeat(MAX_RESUMABLE_RESULT - 3), "y".repeat(MAX_RESUMABLE_RESULT));
    let observation = feed(&mut n, &message("m2", AGENT, &long));
    let text = said(only(&observation)).3;
    assert!(text.len() <= MAX_RESUMABLE_RESULT + 3 && !text.contains("hun"), "{}", text.len());
}

#[test]
fn the_result_of_a_run_is_the_report_it_handed_back() {
    let mut n = launched(normalizer());
    let observation = feed(&mut n, &notified(json!({"text":"RED","toolUseId":"toolu_hb"})));
    assert_eq!(result_of(&observation), "RED");
    // The peer frame that follows finds the run although it ended.
    assert_eq!(said(only(&feed(&mut n, &handback("p1", AGENT, "RED")))).1, "toolu_1");
}

#[test]
fn without_a_report_the_result_is_the_summary() {
    for report in [Value::Null, json!({"text":""}), json!("not an object"), json!({"text":7})] {
        let mut n = launched(normalizer());
        let observation = feed(&mut n, &notified(report.clone()));
        assert_eq!(result_of(&observation), PLACEHOLDER, "{report}");
    }
}

#[test]
fn a_run_stored_before_a_restart_is_found_by_its_task() {
    let mut first = launched(normalizer());
    let observation = feed(&mut first, &notified(json!({"text":"RED"})));
    let mut n = normalizer();
    n.seed_subagents(&[observation.updates[0].after.clone()]);
    n.begin_turn("turn-2");
    assert_eq!(said(only(&feed(&mut n, &handback("p1", AGENT, "RED")))).1, "toolu_1");
}

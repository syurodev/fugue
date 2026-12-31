//! The words that wait for a turn's first row are `requesting` (FUG-711): it has to outlast what the CLI sends before the
//! first block, and end wherever the wait ends.

use fugue_vendor_contract::Observation;
use serde_json::{json, Value};

use super::{normalizer, read};
use crate::Normalizer;

fn feed(n: &mut Normalizer, value: &Value) -> Observation {
    n.normalize(value.to_string().as_bytes()).unwrap_or_else(|error| panic!("{error}"))
}

/// The lines at which `requesting` began and ended, over a recorded session.
fn waits(name: &str) -> Vec<(usize, usize)> {
    let mut n = normalizer();
    let (mut since, mut out) = (None, Vec::new());
    for (at, line) in read(&format!("fixtures/{name}.jsonl")).split('\n').filter(|line| !line.trim().is_empty()).enumerate() {
        let observation = n.normalize(line.as_bytes()).unwrap_or_else(|error| panic!("{name} {}: {error}", at + 1));
        let Some(activity) = observation.activity else { continue };
        if activity.name == "requesting" {
            since = since.or(Some(at + 1));
        } else if let Some(from) = since.take() {
            out.push((from, at + 1));
        }
    }
    out
}

/// The CLI's order is `requesting`, the replay of the send, `message_start`, then the blocks. The wait ends at the first
/// delta of a text or a thought, or at the frame of a tool call, which is the first that draws its row.
#[test]
fn recorded_sessions_wait_until_the_first_block_that_draws_a_row() {
    assert_eq!(waits("claude-2.1.335-session1-normal"), [(13, 17)]);
    assert_eq!(waits("claude-2.1.331-session1-initialize"), [(7, 11)]);
    assert_eq!(waits("claude-2.1.336-session1-compact").first(), Some(&(11, 15)));
    assert_eq!(waits("claude-2.1.336-session2-interrupt-echo").first(), Some(&(11, 16)));
    assert_eq!(waits("claude-2.1.319-session1"), [(10, 19), (25, 29), (58, 61)]);
    assert_eq!(waits("claude-2.1.319-session3-steer"), [(12, 22), (31, 34)]);
}

fn waiting() -> Normalizer {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    let requesting = feed(&mut n, &json!({"type":"system","subtype":"status","status":"requesting","uuid":"s-1"}));
    assert_eq!(requesting.activity.map(|activity| activity.name).as_deref(), Some("requesting"));
    n
}

fn name_after(frame: &Value) -> Option<String> {
    feed(&mut waiting(), frame).activity.map(|activity| activity.name)
}

#[test]
fn the_wait_ends_at_an_error_an_interrupt_a_result_and_an_approval() {
    let ends = [
        json!({"type":"stream_event","uuid":"e-1","api_message_id":"m1","event":{"type":"error","index":0}}),
        json!({"type":"user","uuid":"u-1","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}}),
        json!({"type":"result","subtype":"error_during_execution","is_error":true,"uuid":"r-1","usage":{}}),
        json!({"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash",
            "tool_use_id":"toolu_1","input":{"command":"ls"}}}),
    ];
    for frame in &ends {
        assert_eq!(name_after(frame).as_deref(), Some(""), "{frame}");
    }
}

#[test]
fn a_subagents_frames_and_requests_and_the_replay_of_a_send_do_not_end_the_wait() {
    let still = [
        json!({"type":"stream_event","uuid":"e-1","api_message_id":"m9","parent_tool_use_id":"toolu_9",
            "event":{"type":"message_start","index":0}}),
        json!({"type":"assistant","uuid":"a-1","parent_tool_use_id":"toolu_9","message":{"id":"m9","role":"assistant",
            "content":[{"type":"text","text":"made up"}]}}),
        json!({"type":"user","uuid":"u-1","isReplay":true,"message":{"role":"user","content":[{"type":"text","text":"made up"}]}}),
        json!({"type":"stream_event","uuid":"e-2","api_message_id":"m1","event":{"type":"message_start","index":0}}),
        json!({"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash",
            "tool_use_id":"toolu_1","agent_id":"agent-1","input":{"command":"ls"}}}),
    ];
    for frame in &still {
        assert_eq!(name_after(frame), None, "{frame}");
    }
}

/// Only `requesting` outlasts the start of the output: any other word ends at it.
#[test]
fn another_status_ends_at_the_first_output() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    let said = feed(&mut n, &json!({"type":"system","subtype":"status","status":"made_up_status","uuid":"s-1"}));
    assert_eq!(said.activity.map(|activity| activity.name).as_deref(), Some("made_up_status"));
    let started =
        feed(&mut n, &json!({"type":"stream_event","uuid":"e-1","api_message_id":"m1","event":{"type":"message_start","index":0}}));
    assert_eq!(started.activity.map(|activity| activity.name).as_deref(), Some(""));
}

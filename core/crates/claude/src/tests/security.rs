//! Untrusted input: what is refused, what stays bounded and what leaves unmasked.

use std::borrow::Cow;
use std::sync::Arc;

use fugue_process::MAX_FRAME_SIZE;
use fugue_transcript::Redactor;
use fugue_vendor_contract::{Decision, Observation};
use proptest::prelude::*;
use serde_json::{json, Value};

use super::{normalizer, read};
use crate::Normalizer;

pub(super) const SECRET: &str = "hunter2secret";

pub(super) struct Mask;

impl Redactor for Mask {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if text.contains(SECRET) {
            Cow::Owned(text.replace(SECRET, "***"))
        } else {
            Cow::Borrowed(text)
        }
    }
}

/// Every field of an observation that holds vendor text in the clear.
pub(super) fn cleartext(o: &Observation) -> String {
    let mut out = Vec::new();
    let items = o.records.iter().chain(o.updates.iter().flat_map(|u| [&u.before, &u.after]));
    out.extend(items.filter_map(|i| i.metadata.as_ref()).map(|m| format!("{m:?}")));
    if let Some(init) = &o.init {
        out.extend([&init.version, &init.session_id, &init.model, &init.permission_mode].map(Clone::clone));
        out.extend(init.slash_commands.iter().map(|c| format!("{} {}", c.name, c.description)));
    }
    out.extend(o.commands.iter().flatten().map(|c| format!("{} {}", c.name, c.description)));
    if let Some(quota) = &o.quota {
        out.extend(quota.windows.iter().map(|w| format!("{} {}", w.name, w.status)));
    }
    if let Some(r) = &o.server_request {
        out.push(r.summary.clone());
        for q in &r.questions {
            out.extend([q.header.clone(), q.question.clone()]);
            out.extend(q.options.iter().map(|o| format!("{} {} {}", o.key, o.label, o.description)));
        }
    }
    out.extend(o.control_response.iter().map(|r| format!("{} {}", r.subtype, r.error)));
    out.extend(o.turn_end.iter().map(|e| e.failure_code.clone()));
    out.extend(o.activity.iter().map(|a| a.name.clone()));
    out.extend([o.title.clone(), o.permission_mode.clone()]);
    out.join("\n")
}

#[test]
fn every_cleartext_field_is_masked() {
    let s = SECRET;
    let frames = [
        json!({"type":"system","subtype":"init","session_id":s,"model":s,"permissionMode":s,"claude_code_version":s,
            "slash_commands":[s],"commands":[{"name":s,"description":s}]}),
        json!({"type":"system","subtype":"commands_changed","slash_commands":[s]}),
        json!({"type":"system","subtype":"status","status":s,"uuid":"u1","permissionMode":s}),
        json!({"type":"system","subtype":"session_title_changed","title":s}),
        json!({"type":"assistant","uuid":"u2","message":{"id":"m1","model":s,"content":[
            {"type":"tool_use","id":"t1","name":s,"input":{}},
            {"type":"tool_use","id":"t2","name":"Agent","input":{"description":s}}]}}),
        json!({"type":"system","subtype":"task_started","task_id":s,"tool_use_id":"t2"}),
        json!({"type":"system","subtype":"task_progress","task_id":s,"tool_use_id":"t2","last_tool_name":s}),
        json!({"type":"assistant","parent_tool_use_id":"t2","message":{"id":"m2","model":s,"content":[
            {"type":"tool_use","id":"c1","name":s,"input":{}}]}}),
        json!({"type":"rate_limit_event","uuid":"u3","rate_limit_info":{"rateLimitType":s,"status":s,"utilization":0.5}}),
        json!({"type":"control_response","response":{"request_id":"r","subtype":"error","error":s}}),
        json!({"type":"result","subtype":s,"is_error":true,"uuid":"u4","usage":{}}),
        json!({"type":"control_request","request_id":"a","request":{"subtype":"can_use_tool","tool_name":s,"input":{"k":s}}}),
        json!({"type":"control_request","request_id":"b","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion",
            "requires_user_interaction":true,"input":{"questions":[{"question":s,"header":s,"options":[{"label":s,"description":s}]}]}}}),
    ];
    let mut n = Normalizer::new("session-1", Arc::new(Mask));
    n.begin_turn("turn-1");
    let mut masked = 0;
    for frame in frames {
        let text = cleartext(&n.normalize(frame.to_string().as_bytes()).unwrap());
        assert!(!text.contains(s), "{frame}: {text}");
        masked += text.matches("***").count();
    }
    assert!(masked > 20, "{masked}");
    let titled = json!({ "title": s }).to_string();
    assert_eq!(crate::title_answer(&titled, &Mask).unwrap().as_deref(), Some("***"));
    let applied = json!({"applied": {"effort": s}}).to_string();
    assert_eq!(crate::applied_effort(&applied, &Mask).as_deref(), Some("***"));
    // The vendor gets its own label back for the masked option.
    let answers = [("q1".to_owned(), vec!["redacted-1".to_owned()])].into();
    let decision = Decision { allow: true, answers, ..Decision::default() };
    let wrote = String::from_utf8(n.control_answer("b", &decision).unwrap()).unwrap();
    assert!(wrote.contains(&format!("\"answers\":{{\"{s}\":\"{s}\"}}")), "{wrote}");
}

#[test]
fn oversized_deep_and_broken_frames_are_refused_without_echo() {
    let mut n = normalizer();
    let huge = format!("{{\"type\":\"x\",\"a\":\"{}\"}}", "a".repeat(MAX_FRAME_SIZE));
    let deep = format!("{{\"type\":\"x\",\"a\":{}{}}}", "[".repeat(100_000), "]".repeat(100_000));
    for line in [huge.as_str(), deep.as_str(), "[1]", "\"x\"", "{\"type\":1}", "{\"type\":\"a\"} {}", SECRET, ""] {
        let error = n.normalize(line.as_bytes()).unwrap_err().to_string();
        assert!(!error.contains(SECRET) && error.len() < 100, "{error}");
    }
}

fn feed(n: &mut Normalizer, value: &Value) -> Observation {
    n.normalize(value.to_string().as_bytes()).unwrap()
}

#[test]
fn state_stays_bounded_under_a_flood() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    let input = json!({"description": "x".repeat(32 << 10)});
    for i in 0..6000 {
        let id = format!("t{i}");
        let message = json!({"id": format!("m{i}"), "content": [{"type":"tool_use","id":id,"name":"Agent","input":input.clone()},
            {"type":"text","text":"y"}]});
        feed(&mut n, &json!({"type":"assistant","uuid":format!("u{i}"),"message":message}));
        feed(
            &mut n,
            &json!({"type":"assistant","parent_tool_use_id":id,"message":{"id":"m","content":[
            {"type":"tool_use","id":format!("c{i}"),"name":"Agent","input":{}}]}}),
        );
        feed(&mut n, &json!({"type":"system","subtype":"hook_started","hook_id":format!("h{i}"),"uuid":format!("h{i}")}));
        feed(&mut n, &json!({"type":format!("kind{i}"),"uuid":format!("k{i}")}));
        feed(
            &mut n,
            &json!({"type":"control_request","request_id":format!("r{i}"),"request":{"subtype":"can_use_tool",
            "tool_name":"AskUserQuestion","requires_user_interaction":true,"input":{"questions":[{"question":"q"}]}}}),
        );
        feed(
            &mut n,
            &json!({"type":"control_request","request_id":format!("g{i}"),"request":{"subtype":"can_use_tool","tool_name":"Read",
            "input":{},"permission_suggestions":[{"type":"addRules","behavior":"allow","rules":[{"toolName":"WebSearch"}]}]}}),
        );
    }
    let [items, runs, links, events, counters] = n.tracked_counts();
    assert!(items <= 4096 && runs <= 4096 && links <= 4096 && events <= 4096 && counters <= 2048, "{:?}", n.tracked_counts());
    assert_eq!(n.pending_requests(), (64, 64));
    // The counts above bound entries; these bound what the entries hold, with large values.
    let big = "x".repeat(100 << 10);
    for i in 0..200 {
        let id = format!("big{i}");
        feed(&mut n, &json!({"type":"assistant","message":{"id":id,"content":[{"type":"tool_use","id":id,"name":"Agent","input":{}}]}}));
        feed(&mut n, &json!({"type":"system","subtype":"task_started","tool_use_id":id,"task_id":id}));
        feed(&mut n, &json!({"type":"system","subtype":"task_notification","tool_use_id":id,"status":"completed","summary":big}));
        feed(&mut n, &json!({"type":"control_response","response":{"request_id":id,"subtype":"success","response":{"mode":big}}}));
    }
    let [hooks, resumable, answers, owned] = n.held();
    assert!(hooks <= 4 << 20 && resumable <= 8 << 20 && answers <= 8 << 20 && owned <= 4096, "{:?}", n.held());
    n.close();
    assert_eq!(n.pending_requests(), (0, 0));
}

/// The recorded frames, to mutate.
fn corpus() -> Vec<String> {
    let vectors: Value = serde_json::from_str(&read("rust/vectors.json")).unwrap();
    let mut lines: Vec<String> = vectors["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["lines"].as_array().unwrap().iter().filter_map(|l| l.as_str().map(str::to_owned)))
        .filter(|l| l.len() < 4096)
        .collect();
    lines.extend(read("fixtures/claude-2.1.339-subagents.jsonl").lines().map(str::to_owned));
    lines
}

/// A recorded frame with a slice replaced by arbitrary bytes.
fn mutated(corpus: Vec<String>) -> impl Strategy<Value = Vec<u8>> {
    let pick = 0..corpus.len();
    (pick, any::<prop::sample::Index>(), 0usize..24, prop::collection::vec(any::<u8>(), 0..24)).prop_map(move |(line, at, cut, junk)| {
        let mut bytes = corpus[line].as_bytes().to_vec();
        let at = at.index(bytes.len() + 1);
        let end = (at + cut).min(bytes.len());
        bytes.splice(at..end, junk);
        bytes
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn any_frames_leave_valid_bounded_observations(
        frames in prop::collection::vec(prop_oneof![8 => mutated(corpus()), 1 => prop::collection::vec(any::<u8>(), 0..200)], 0..40)
    ) {
        let mut n = Normalizer::new("session-1", Arc::new(Mask));
        n.begin_turn("turn-1");
        for frame in frames {
            if let Ok(o) = n.normalize(&frame) {
                for item in &o.records {
                    prop_assert!(item.validate().is_ok());
                }
                prop_assert!(o.records.len() <= 2048 && o.updates.len() <= 2048);
            }
        }
        n.finish();
    }
}

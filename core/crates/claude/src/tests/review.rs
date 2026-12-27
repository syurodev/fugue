//! One test per finding of the first review of the port: each fails without its fix.

use std::sync::Arc;

use fugue_transcript::{Content, Item, Metadata};
use fugue_vendor_contract::{Decision, Observation};
use serde_json::{json, Value};

use super::security::{cleartext, Mask, SECRET};
use crate::Normalizer;

/// What is left of the secret by a cut made before the mask.
const HALF: &str = "hunter";

fn masked() -> Normalizer {
    let mut n = Normalizer::new("session-1", Arc::new(Mask));
    n.begin_turn("turn-1");
    n
}

fn feed(n: &mut Normalizer, value: &Value) -> Observation {
    n.normalize(value.to_string().as_bytes()).unwrap()
}

/// A secret that straddles a cap of `max` bytes.
fn straddling(max: usize) -> String {
    format!("{}{SECRET}", "a".repeat(max - HALF.len()))
}

fn ask(id: &str, labels: &[&str]) -> Value {
    let options: Vec<Value> = labels.iter().map(|l| json!({"label": l})).collect();
    json!({"type":"control_request","request_id":id,"request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion",
        "requires_user_interaction":true,"permission_suggestions":[{"type":"addRules"}],
        "input":{"questions":[{"question":"q","options":options}]}}})
}

fn answered(n: &mut Normalizer, id: &str, key: &str) -> String {
    let answers = [("q1".to_owned(), vec![key.to_owned()])].into();
    let decision = Decision { allow: true, answers, ..Decision::default() };
    String::from_utf8(n.control_answer(id, &decision).unwrap()).unwrap()
}

#[test]
fn a_stand_in_key_never_names_another_option() {
    for pick in 0..2 {
        let mut n = masked();
        let card = feed(&mut n, &ask("a", &["redacted-2", SECRET])).server_request.unwrap();
        let keys: Vec<_> = card.questions[0].options.iter().map(|o| o.key.clone()).collect();
        assert_ne!(keys[0], keys[1]);
        let want = ["redacted-2", SECRET][pick];
        assert!(answered(&mut n, "a", &keys[pick]).contains(&format!("\"q\":\"{want}\"")), "{keys:?}");
    }
}

#[test]
fn a_reused_request_id_forgets_the_earlier_request() {
    let mut n = masked();
    feed(&mut n, &ask("a", &["yes"]));
    feed(&mut n, &json!({"type":"control_request","request_id":"a","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{}}}));
    assert_eq!(n.pending_requests(), (0, 0));
    let decision = Decision { allow: true, allow_session: true, ..Decision::default() };
    let wrote = String::from_utf8(n.control_answer("a", &decision).unwrap()).unwrap();
    assert!(!wrote.contains("updatedPermissions") && !wrote.contains("questions"), "{wrote}");
}

fn agent(id: &str, name: &str, description: &str) -> Value {
    json!({"type":"assistant","uuid":id,"message":{"id":id,"content":[
        {"type":"tool_use","id":id,"name":"Agent","input":{"subagent_type":name,"description":description}}]}})
}

#[test]
fn finished_hooks_held_for_the_first_turn_are_bounded_by_bytes() {
    let mut n = Normalizer::new("session-1", Arc::new(Mask));
    let output = "o".repeat(200 << 10);
    for i in 0..200 {
        feed(&mut n, &json!({"type":"system","subtype":"hook_response","hook_id":format!("h{i}"),"output":output}));
    }
    assert!(n.held()[0] <= 4 << 20, "{:?}", n.held());
    n.begin_turn("turn-1");
    let attached = feed(&mut n, &json!({"type":"system","subtype":"status","status":""}));
    let longest = attached.records.iter().filter_map(|r| match &r.content {
        Some(Content::Notice(c)) => Some(c.text.len()),
        _ => None,
    });
    assert_eq!(longest.max(), Some(64 << 10));
}

#[test]
fn ended_subagents_and_control_answers_are_bounded_by_bytes() {
    let mut n = masked();
    let long = "d".repeat(100 << 10);
    for i in 0..200 {
        let id = format!("t{i}");
        let started = feed(&mut n, &agent(&id, &long, &long));
        let Some(Content::Subagent(content)) = &started.records[0].content else { panic!("no subagent") };
        assert!(content.name.len() <= 256 && content.description.len() <= 4 << 10);
        feed(&mut n, &json!({"type":"system","subtype":"task_started","tool_use_id":id,"task_id":format!("task{i}")}));
        feed(&mut n, &json!({"type":"system","subtype":"task_notification","tool_use_id":id,"status":"completed","summary":long}));
        let payload = json!({"mode": "p".repeat(200 << 10)});
        feed(&mut n, &json!({"type":"control_response","response":{"request_id":id,"subtype":"success","response":payload}}));
    }
    let [_, resumable, answers, _] = n.held();
    assert!(resumable <= 8 << 20 && answers <= 8 << 20, "{:?}", n.held());
    let huge = json!({"mode": "p".repeat(5 << 20)});
    let routed = feed(&mut n, &json!({"type":"control_response","response":{"request_id":"big","subtype":"success","response":huge}}));
    assert!(routed.control_response.is_some() && n.take_control_answer("big").is_none());
}

fn tools(prefix: &str, count: usize) -> Vec<Value> {
    (0..count).map(|i| json!({"type":"tool_use","id":format!("{prefix}-{i}"),"name":"Bash","input":{}})).collect()
}

#[test]
fn nested_calls_are_bounded_over_all_subagents() {
    let mut n = masked();
    for a in 0..5 {
        let id = format!("t{a}");
        feed(&mut n, &agent(&id, "", ""));
        let message = json!({"id":"m","content":tools("same", 1000)});
        feed(&mut n, &json!({"type":"assistant","parent_tool_use_id":id,"message":message}));
    }
    assert!(n.held()[3] <= 4096, "{:?}", n.held());
}

#[test]
fn an_untracked_subagent_has_no_run() {
    let mut n = masked();
    for i in 0..4 {
        feed(&mut n, &json!({"type":"assistant","message":{"id":"m","content":tools(&format!("b{i}"), 1024)}}));
    }
    feed(&mut n, &agent("late", "", ""));
    assert_eq!(n.tracked_counts()[..2], [4096, 0]);
}

#[test]
fn the_request_detail_is_verbatim_and_never_printed() {
    let body = json!({"command": format!("echo {SECRET} && rm -rf /")});
    let request = json!({"subtype":"can_use_tool","tool_name":"Bash","input":body});
    let o = feed(&mut masked(), &json!({"type":"control_request","request_id":"a","request":request}));
    let card = o.server_request.as_ref().unwrap();
    assert_eq!(card.detail.reveal(), body.to_string());
    let printed = format!("{:?} {:?} {o:?}", card.detail, card);
    assert!(!printed.contains(HALF), "{printed}");
}

#[test]
fn a_null_payload_is_relayed_as_written() {
    let request = json!({"subtype":"can_use_tool","input":null,"permission_suggestions":null});
    let card = feed(&mut masked(), &json!({"type":"control_request","request_id":"a","request":request})).server_request.unwrap();
    assert_eq!(card.detail.reveal(), "null");
    assert!(!card.options.contains(&"allow_session".to_owned()));
}

fn assert_whole(context: &str, text: &str) {
    assert!(!text.contains(HALF), "{context}: a cut left half a secret: {}", &text[text.len().saturating_sub(80)..]);
}

#[test]
fn every_cut_of_a_cleartext_field_is_masked_first() {
    let id = straddling(256);
    let frames = [
        json!({"type":"system","subtype":"session_title_changed","title":straddling(256)}),
        json!({"type":"control_response","response":{"request_id":"d","subtype":"success",
            "response":{"commands":[{"name":"n","description":straddling(200)}]}}}),
        json!({"type":"system","subtype":"init","model":id,"session_id":id,"claude_code_version":id,"permissionMode":id,
            "slash_commands":["n", id]}),
        json!({"type":"system","subtype":"status","status":id,"permissionMode":id}),
        json!({"type":"control_request","request_id":"a","request":{"subtype":"can_use_tool","tool_name":id,"input":{}}}),
        json!({"type":"control_response","response":{"request_id":"e","subtype":id,"error":straddling(64 << 10)}}),
        json!({"type":"assistant","uuid":"u","message":{"id":"m","model":id,"content":[
            {"type":"text","text":"t"},{"type":"tool_use","id":"c","name":id,"input":{}},
            {"type":"tool_use","id":"s","name":"Agent","input":{}}]}}),
        json!({"type":"system","subtype":"task_started","tool_use_id":"s","task_id":id}),
        json!({"type":"system","subtype":"task_progress","tool_use_id":"s","last_tool_name":id,"usage":{"tool_uses":1}}),
        json!({"type":"rate_limit_event","rate_limit_info":{"rateLimitType":format!("{}\u{1}", straddling(64)),"status":id}}),
        json!({"type":"result","subtype":id,"is_error":true,"usage":{}}),
    ];
    let mut n = masked();
    for frame in frames {
        let kind = format!("{} {}", frame["type"], frame["subtype"]);
        assert_whole(&kind, &cleartext(&feed(&mut n, &frame)));
    }
}

#[test]
fn every_cut_of_a_control_answer_is_masked_first() {
    let id = straddling(256);
    let usage = json!({"totalTokens":1,"maxTokens":2,"model":id,"categories":[{"name":id}]}).to_string();
    assert_whole("usage", &format!("{:?}", crate::context_usage(&usage, &Mask).map(|u| (u.model, u.categories[0].name.clone()))));
    let servers = json!({"servers":[{"name":id,"status":id}]}).to_string();
    let servers = crate::mcp_status(&servers, &Mask).unwrap();
    assert_whole("mcp", &format!("{} {}", servers[0].name, servers[0].status));
    let effort = json!({"applied":{"effort":id}}).to_string();
    assert_whole("effort", &crate::applied_effort(&effort, &Mask).unwrap());
    let listing = json!({"type":"control_response","response":{"request_id":"l","subtype":"success",
        "response":{"models":[{"value":"v","displayName":id}]}}});
    let models = crate::model_listing(listing.to_string().as_bytes(), "l", &Mask).unwrap().unwrap();
    assert_whole("models", &models[0].label);
    let title = json!({"title": straddling(256)}).to_string();
    assert_whole("title", &crate::title_answer(&title, &Mask).unwrap().unwrap());
}

#[test]
fn a_title_is_cleaned_before_it_is_masked() {
    let title = json!({"title": "hunter2\u{1}secret"}).to_string();
    assert_eq!(crate::title_answer(&title, &Mask).unwrap().as_deref(), Some("***"));
}

fn notice_texts(records: &[Item]) -> Vec<String> {
    records
        .iter()
        .filter_map(|r| match &r.content {
            Some(Content::Notice(c)) => Some(c.text.clone()),
            _ => None,
        })
        .collect()
}

fn user(content: &Value) -> Value {
    json!({"type":"user","uuid":"u","message":{"role":"user","content":content}})
}

#[test]
fn leading_space_does_not_use_up_a_banner() {
    let output = format!("<local-command-stdout>{}hello world</local-command-stdout>", " ".repeat(7000));
    let o = feed(&mut masked(), &user(&json!(output)));
    assert_eq!(notice_texts(&o.records), ["hello world"]);
}

#[test]
fn a_block_start_with_a_wrong_type_is_unsupported() {
    for field in ["type", "text", "thinking", "signature", "id", "name"] {
        let mut block = json!({"type":"text"});
        block[field] = json!(5);
        let frame = json!({"type":"stream_event","api_message_id":"m","event":{"type":"content_block_start","content_block":block}});
        let o = feed(&mut masked(), &frame);
        assert_eq!(code(&o), ["unsupported_event"], "{field}");
    }
}

#[test]
fn a_synthetic_frame_without_content_is_not_a_summary() {
    let frame = |message: Value| json!({"type":"user","isSynthetic":true,"message":message});
    let o = feed(&mut masked(), &frame(json!({"role":"user"})));
    assert_eq!(code(&o), ["unsupported_event"]);
    // An empty one is a summary only where a boundary asks for one.
    let empty = frame(json!({"role":"user","content":null}));
    let mut n = masked();
    assert!(feed(&mut n, &empty).records.is_empty());
    feed(&mut n, &json!({"type":"system","subtype":"compact_boundary","compact_metadata":{"pre_tokens":1}}));
    let o = feed(&mut n, &empty);
    assert!(matches!(&o.updates[0].after.metadata, Some(Metadata::Notice(m)) if m.code == "compacted"));
}

#[test]
fn blocks_over_the_cap_are_reported() {
    let results: Vec<Value> = (0..1025).map(|i| json!({"type":"tool_result","tool_use_id":format!("x{i}")})).collect();
    let dropped = |o: &Observation, label: &str| notice_texts(&o.records).iter().any(|t| t.starts_with(label));
    assert!(dropped(&feed(&mut masked(), &user(&json!(results))), "user/too_many_blocks"));
    let mut n = masked();
    feed(&mut n, &agent("s", "", ""));
    let mut frame = user(&json!(results));
    frame["parent_tool_use_id"] = json!("s");
    assert!(dropped(&feed(&mut n, &frame), "user/too_many_blocks"));
    let frame = json!({"type":"assistant","parent_tool_use_id":"s","message":{"id":"m","content":tools("c", 1025)}});
    assert!(dropped(&feed(&mut n, &frame), "assistant/too_many_blocks"));
}

fn code(o: &Observation) -> Vec<String> {
    o.records
        .iter()
        .filter_map(|r| match &r.metadata {
            Some(Metadata::Notice(m)) => Some(m.code.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_oldest_pending_input_makes_room_for_the_newest() {
    let replay = |uuid: &str| json!({"type":"user","uuid":uuid,"isReplay":true,"message":{"role":"user"}});
    let result = json!({"type":"result","subtype":"success","uuid":"r","usage":{}});
    let mut n = masked();
    for i in 0..300 {
        n.register_steer("turn-1", &format!("steer{i}"));
    }
    feed(&mut n, &result);
    assert_eq!(code(&feed(&mut n, &replay("steer299"))), ["late_steer"]);

    let mut n = masked();
    for i in 0..300 {
        n.register_send("turn-1", &format!("send{i}"));
    }
    feed(&mut n, &result);
    let uuid = "0f8fad5b-d9cb-469f-a165-70867728950e";
    feed(&mut n, &json!({"type":"assistant","uuid":uuid,"message":{"id":"m","content":[{"type":"text","text":"y"}]}}));
    assert_eq!(code(&feed(&mut n, &replay("send299"))), ["absorbed_into_vendor_turn"]);
}

#[test]
fn a_delta_does_not_copy_the_streamed_text() {
    let mut n = masked();
    let event = |event: Value| json!({"type":"stream_event","api_message_id":"m","event":event});
    feed(&mut n, &event(json!({"type":"content_block_start","content_block":{"type":"text"}})));
    let delta = event(json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"x"}}));
    let first = feed(&mut n, &delta).partial.unwrap().text;
    let held = Arc::as_ptr(&first);
    drop(first);
    let second = feed(&mut n, &delta).partial.unwrap().text;
    assert_eq!((Arc::as_ptr(&second), Arc::strong_count(&second), second.as_str()), (held, 2, "xx"));
}

#[test]
fn a_changed_list_reads_no_more_terminal_names_than_the_cap() {
    let mut terminal: Vec<String> = (0..1024).map(|i| format!("t{i}")).collect();
    terminal.push("keep".to_owned());
    let mut n = masked();
    feed(&mut n, &json!({"type":"system","subtype":"commands_changed","slash_commands":["keep"],"terminal_slash_commands":terminal}));
    let names: Vec<String> = n.slash_commands().into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["keep"]);
}

#[test]
fn a_command_whose_name_does_not_read_as_written_is_not_listed() {
    let mut n = masked();
    let listed = ["one", "two\nrm", "\u{1b}[2Jthree", "fo\u{202e}ur", "five"];
    feed(&mut n, &json!({"type":"system","subtype":"commands_changed","slash_commands":listed}));
    let names: Vec<String> = n.slash_commands().into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["one", "five"]);
}

#[test]
fn an_uppercase_frame_uuid_opens_no_vendor_turn() {
    let mut n = masked();
    n.begin_turn("turn-1");
    feed(&mut n, &json!({"type": "result", "subtype": "success", "is_error": false, "result": "ok", "session_id": "s"}));
    let message = json!({"id": "m9", "role": "assistant", "content": [{"type": "text", "text": "later"}]});
    let frame = json!({"type": "assistant", "uuid": "018E3A24-7EF5-7000-8000-000000000002", "message": message});
    let observation = feed(&mut n, &frame);
    assert!(!observation.records.is_empty());
    assert!(observation.records.iter().all(|item| !item.turn_id.starts_with("vendor-")));
}

#[test]
fn a_changed_command_list_is_reported_without_an_init() {
    let mut n = masked();
    let observation = feed(&mut n, &json!({"type":"system","subtype":"commands_changed","slash_commands":["keep"]}));
    let names: Vec<String> = observation.commands.unwrap().into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["keep"]);
    assert!(observation.init.is_none());
    // A frame without a list reports none, which is not an empty one.
    let silent = feed(&mut n, &json!({"type":"system","subtype":"commands_changed"}));
    assert!(silent.commands.is_none());
}

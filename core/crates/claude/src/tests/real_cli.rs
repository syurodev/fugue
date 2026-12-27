//! What the first trial with the real CLI showed and a scripted fake had hidden (FUG-660). The
//! frames are those of the CLI, cut to what matters, with made-up text.

use std::sync::{Arc, Mutex};

use fugue_vendor_contract::{CloseReason, Decision, Observation, Session};
use serde_json::{json, Value};

use super::normalizer;
use super::security::{Mask, SECRET};
use super::session::{admitted, config, input, open, spec, until, written, Dir};
use crate::{ClaudeAdapter, Normalizer};

const DECLINED: &str = "The user declined this request.";

fn feed(n: &mut Normalizer, value: &Value) -> Observation {
    n.normalize(value.to_string().as_bytes()).unwrap()
}

/// The status after a mode switch, and after the CLI left plan mode itself.
fn mode_status(mode: &str) -> Value {
    json!({"type":"system","subtype":"status","status":null,"permissionMode":mode,"uuid":"s-1"})
}

fn running_tool() -> Value {
    json!({"type":"assistant","uuid":"a1","message":{"id":"m1","role":"assistant",
        "content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"sleep 20"}}]}})
}

#[test]
fn a_status_names_the_mode_in_effect() {
    let mut n = normalizer();
    assert_eq!(feed(&mut n, &mode_status("plan")).permission_mode, "plan");
    assert_eq!(feed(&mut n, &mode_status("default")).permission_mode, "default");
    assert_eq!(feed(&mut n, &mode_status("manual")).permission_mode, "default");
    // Read as that of init: named as it is, for the host to show and never to send back.
    let unknown = feed(&mut n, &mode_status("somethingNew")).permission_mode;
    assert_eq!(unknown, "somethingNew");
    assert!(crate::validate_mode(&unknown).is_err());
    let requesting = feed(&mut n, &json!({"type":"system","subtype":"status","status":"requesting","uuid":"s-2"}));
    assert_eq!(requesting.permission_mode, "");
    // A subagent's mode is not the session's.
    let mut nested = mode_status("acceptEdits");
    nested["parent_tool_use_id"] = json!("toolu_9");
    assert_eq!(feed(&mut n, &nested).permission_mode, "");
}

#[test]
fn a_status_that_only_reports_the_mode_is_no_request() {
    let mut n = normalizer();
    assert_eq!(feed(&mut n, &mode_status("plan")).activity, None, "idle");
    n.begin_turn("turn-1");
    feed(&mut n, &running_tool());
    assert_eq!(feed(&mut n, &mode_status("acceptEdits")).activity, None, "while a command runs");
    // A compaction goes on through a switch of the mode, and its end is still seen.
    let compacting = json!({"type":"system","subtype":"status","status":"compacting","uuid":"s-2"});
    assert_eq!(feed(&mut n, &compacting).records.len(), 1);
    assert_eq!(feed(&mut n, &mode_status("plan")).activity, None);
    assert_eq!(feed(&mut n, &compacting).records.len(), 0, "the notice is revised, not repeated");
    let done = json!({"type":"system","subtype":"status","status":null,"compact_result":"success","permissionMode":"plan","uuid":"s-3"});
    assert_eq!(feed(&mut n, &done).activity.unwrap().name, "requesting");
}

#[test]
fn both_echoes_of_an_interrupt_are_silent() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    for marker in ["[Request interrupted by user]", "[Request interrupted by user for tool use]"] {
        let echo = json!({"type":"user","uuid":"u-1","message":{"role":"user","content":[{"type":"text","text":marker}]}});
        let seen = feed(&mut n, &echo);
        assert!(seen.records.is_empty() && seen.updates.is_empty(), "{marker}: {seen:?}");
    }
}

/// The answer to `initialize`, as far as the command menu reads it.
fn initialized(request_id: &str) -> Value {
    json!({"type":"control_response","response":{"subtype":"success","request_id":request_id,"response":{"commands":[
        {"name":"context","description":"Show current context usage","argumentHint":"","builtin":true},
        {"name":"doctor","description":"Health check","argumentHint":"","builtin":true,"aliases":["checkup"]},
        {"name":"sheets","description":"Work with sheets","argumentHint":"","source":"synced","aliases":["shared-kit:sheets"]},
        {"name":"focus","description":"A command of the user's own","argumentHint":"","source":"user"},
        {"name":"bad\u{7}name","description":"d","argumentHint":""},
        {"name":SECRET,"description":SECRET,"argumentHint":""}
    ],"models":[]}}})
}

#[test]
fn the_menu_has_the_commands_before_the_first_turn() {
    let mut n = Normalizer::new("session-1", Arc::new(Mask));
    assert_eq!(feed(&mut n, &initialized("req-mcp-1")).commands, None, "only the initialize answer");
    let listed = feed(&mut n, &initialized("req-init-1")).commands.unwrap();
    assert_eq!(listed, n.slash_commands());
    let names: Vec<&str> = listed.iter().map(|command| command.name.as_str()).collect();
    // The terminal's own command is left out, a user's command of such a name is not.
    assert_eq!(&names[..3], ["context", "shared-kit:sheets", "focus"], "{names:?}");
    assert_eq!(names.len(), 4, "{names:?}");
    assert!(!format!("{:?}", listed.iter().map(|c| (&c.name, &c.description)).collect::<Vec<_>>()).contains(SECRET));
    assert_eq!(listed[1].description, "Work with sheets");

    // The first init replaces the list, and a synced skill keeps its description there.
    n.begin_turn("turn-1");
    let init = json!({"type":"system","subtype":"init","uuid":"i","session_id":"s","permissionMode":"default",
        "slash_commands":["context","shared-kit:sheets"],"terminal_slash_commands":["doctor"]});
    let init = feed(&mut n, &init).init.unwrap();
    assert_eq!(init.slash_commands, listed[..2]);
    // A later answer changes nothing.
    assert_eq!(feed(&mut n, &initialized("req-init-2")).commands, None);
}

/// The CLI ignores the end of its input while a command runs: the interrupt goes first, and it
/// takes the queued messages with it. The steps of the stop order tell how it went.
#[tokio::test]
async fn closing_during_a_command_interrupts_before_stdin_ends() {
    let dir = Dir::new();
    let steps = Arc::new(Mutex::new(Vec::new()));
    let mut config = config(&dir);
    let told = Arc::clone(&steps);
    config.on_escalation = Some(Arc::new(move |step| told.lock().unwrap().push(step)));
    let session = ClaudeAdapter::new(config).open(&spec(&dir, "tool")).await.unwrap();
    let mut events = session.events().unwrap();
    session.send(input("wait")).await.unwrap();
    until(&mut events, |o| !o.records.is_empty()).await;

    session.close(CloseReason::UserRequest).await.unwrap();
    while events.recv().await.is_some() {}
    assert_eq!(*steps.lock().unwrap(), ["interrupt"], "the CLI had to be signalled");
    assert_eq!(written(&dir, r#""request":{"subtype":"interrupt","cancel_queued":true}"#), 1);
    assert_eq!(written(&dir, "control_response"), 0);
    assert!(session.tree_empty().unwrap());
}

/// A mode the CLI reports after the answer to a switch is the newer one. One thread, so that the
/// reader has both lines before the caller of the switch goes on.
#[tokio::test]
async fn a_switch_does_not_go_over_a_later_report() {
    let dir = Dir::new();
    let (session, _events) = open(&dir, "late-mode").await;
    session.set_permission_mode("plan").await.unwrap();
    assert_eq!(session.permission_mode(), "default");
    session.close(CloseReason::UserRequest).await.unwrap();
}

#[tokio::test]
async fn an_approved_plan_leaves_plan_mode() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "exitplan").await;
    session.set_permission_mode("plan").await.unwrap();
    session.send(input("go")).await.unwrap();
    let seen = until(&mut events, |o| o.turn_end.is_some()).await;
    assert!(seen.iter().any(|o| o.permission_mode == "default"));
    assert_eq!(Session::permission_mode(&session), "default");
    session.close(CloseReason::UserRequest).await.unwrap();
}

/// What an answer's line tells the CLI: the message of a denial, or the error.
fn told(line: &[u8]) -> String {
    let line: Value = serde_json::from_slice(line).unwrap();
    let response = &line["response"];
    let text = if response["subtype"] == "error" { &response["error"] } else { &response["response"]["message"] };
    text.as_str().unwrap().to_owned()
}

fn request(n: &mut Normalizer, id: &str, tool: &str, input: &Value) {
    let interaction = tool == "AskUserQuestion";
    feed(
        n,
        &json!({"type":"control_request","request_id":id,"request":{"subtype":"can_use_tool","tool_name":tool,
        "requires_user_interaction":interaction,"input":input}}),
    );
}

/// An empty message of a refusal ends the conversation at the API, so no answer has one.
#[test]
fn no_answer_tells_the_cli_an_empty_message() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    let question = json!({"questions":[{"question":"q","options":[{"label":"a"}]}]});
    let mut next = 0;
    let mut answered = |n: &mut Normalizer, tool: &str, input: &Value, decision: Decision| {
        next += 1;
        let id = format!("r{next}");
        request(n, &id, tool, input);
        told(&n.control_answer(&id, &decision).unwrap())
    };
    for (note, want) in [
        ("", DECLINED),
        (" \n\t ", DECLINED),
        ("\u{200b}\u{feff}\u{202e}", DECLINED),
        ("\u{3164}\u{2800}\u{fe0f}", DECLINED),
        ("not that one", "not that one"),
        (" no\u{200b}", " no\u{200b}"),
    ] {
        let decision = Decision { message: note.to_owned(), ..Decision::default() };
        for (tool, input) in
            [("Bash", json!({"command":"ls"})), ("ExitPlanMode", json!({"plan":"p"})), ("AskUserQuestion", question.clone())]
        {
            assert_eq!(answered(&mut n, tool, &input, decision.clone()), want, "{tool} {note:?}");
        }
    }
    for decision in [Decision { cancelled: true, ..Decision::default() }, Decision { failed: true, ..Decision::default() }] {
        assert_ne!(answered(&mut n, "Bash", &json!({}), decision).trim(), "");
    }
    // A request id used again, and requests nobody is shown.
    request(&mut n, "twice", "Bash", &json!({}));
    request(&mut n, "twice", "Bash", &json!({}));
    assert_ne!(told(&n.take_refusal().unwrap().1), "");
    assert_ne!(told(&n.control_answer("twice", &Decision::default()).unwrap()), "");
    for subtype in ["elicitation", "request_user_dialog"] {
        feed(&mut n, &json!({"type":"control_request","request_id":subtype,"request":{"subtype":subtype}}));
        assert_ne!(told(&n.take_refusal().unwrap().1), "", "{subtype}");
    }
}

#[tokio::test]
async fn a_denial_without_a_note_leaves_the_conversation_usable() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "ask").await;
    for text in ["clean up", "and again"] {
        session.send(input(text)).await.unwrap();
        if text == "clean up" {
            let seen = until(&mut events, |o| o.server_request.is_some()).await;
            let id = seen.last().unwrap().server_request.as_ref().unwrap().request_id.clone();
            session.resolve(&id, Decision::default(), admitted()).await.unwrap();
        }
        let seen = until(&mut events, |o| o.turn_end.is_some()).await;
        assert_eq!(seen.last().unwrap().turn_end.as_ref().unwrap().outcome, "completed", "{text}");
    }
    assert_eq!(written(&dir, DECLINED), 1);
    session.close(CloseReason::UserRequest).await.unwrap();
}

#[tokio::test]
async fn a_switch_whose_answer_names_no_mode_does_not_go_over_a_report() {
    for (scenario, mode) in [("bare-mode", "plan"), ("bare-mode-left", "default")] {
        let dir = Dir::new();
        let (session, _events) = open(&dir, scenario).await;
        assert_eq!(session.set_permission_mode("plan").await.unwrap().mode, mode, "{scenario}");
        assert_eq!(session.permission_mode(), mode, "{scenario}");
        session.close(CloseReason::UserRequest).await.unwrap();
    }
}

/// The CLI's report of its mode is newer than what a grant of edits implies, also when it comes
/// while the answer is being written.
#[tokio::test]
async fn a_grant_of_edits_does_not_go_over_a_later_report() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "ask-edits-left").await;
    let session = Arc::new(session);
    session.send(input("edit")).await.unwrap();
    until(&mut events, |o| o.server_request.is_some()).await;
    let held = session.answer_written().lock_owned().await;
    let grant = Decision { allow: true, allow_session: true, ..Decision::default() };
    let answering = tokio::spawn({
        let session = Arc::clone(&session);
        async move { session.resolve("cli-1", grant, admitted()).await }
    });
    until(&mut events, |o| o.permission_mode == "plan").await;
    drop(held);
    answering.await.unwrap().unwrap();
    assert_eq!(session.permission_mode(), "plan");
    session.close(CloseReason::UserRequest).await.unwrap();
}

/// A stop waits for the answer to its interrupt before it ends the input.
#[tokio::test]
async fn a_stop_ends_the_input_only_after_the_interrupt_is_answered() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "answers-late").await;
    session.send(input("wait")).await.unwrap();
    session.close(CloseReason::UserRequest).await.unwrap();
    while events.recv().await.is_some() {}
    assert!(session.stop_answered(), "the answer was not seen");
    assert!(!dir.0.join("ended-early").exists(), "the input ended before the answer");
}

/// The wait for that answer is bounded: a CLI that reads and never answers has its input ended
/// long before the stop order would signal it.
#[tokio::test]
async fn a_stop_does_not_wait_long_for_an_answer_that_never_comes() {
    let dir = Dir::new();
    let steps = Arc::new(Mutex::new(Vec::new()));
    let mut config = config(&dir);
    let told = Arc::clone(&steps);
    config.on_escalation = Some(Arc::new(move |step| told.lock().unwrap().push(step)));
    let session = ClaudeAdapter::new(config).open(&spec(&dir, "hang")).await.unwrap();
    session.send(input("wait")).await.unwrap();
    let started = std::time::Instant::now();
    session.close(CloseReason::UserRequest).await.unwrap();
    let took = started.elapsed();
    assert!(!session.stop_answered());
    assert!(took >= std::time::Duration::from_millis(1400) && took < std::time::Duration::from_secs(7), "{took:?}");
    assert_eq!(*steps.lock().unwrap(), ["interrupt"]);
}

/// A message the person wrote in the words of the CLI's echo is a message: its replay opens the
/// turn of a steer that came late.
#[test]
fn a_replayed_message_in_the_words_of_an_echo_is_not_dropped() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    let steer = "11111111-1111-4111-8111-111111111111";
    n.register_steer("turn-1", steer);
    feed(&mut n, &json!({"type":"result","subtype":"success","is_error":false,"result":"ok","session_id":"s"}));
    let replay = json!({"type":"user","uuid":steer,"isReplay":true,
        "message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}});
    let seen = feed(&mut n, &replay);
    assert_eq!(seen.records.len(), 1, "{seen:?}");
}

/// The end of a steered message's command says it was taken, when no start and no replay did.
#[test]
fn a_completed_steer_was_taken() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    let steer = "11111111-1111-4111-8111-111111111111";
    n.register_steer("turn-1", steer);
    let done = json!({"type":"command_lifecycle","command_uuid":steer,"state":"completed","session_id":"s"});
    let taken = feed(&mut n, &done).steer.map(|report| (report.token, report.taken));
    assert_eq!(taken, Some((steer.to_owned(), Some("turn-1".to_owned()))));
    // Said once.
    assert!(feed(&mut n, &done).steer.is_none());
}

/// The end of a command whose turn is over opens no turn: nothing would end it but the result of the next send, whose
/// own turn would then go on for good.
#[test]
fn a_steer_completed_after_its_turn_opens_no_turn() {
    // When the command's start was said: never, before the turn's result, after it.
    for started in [None, Some(false), Some(true)] {
        let mut n = normalizer();
        n.begin_turn("turn-1");
        let steer = "11111111-1111-4111-8111-111111111111";
        n.register_steer("turn-1", steer);
        let lifecycle = |state: &str| json!({"type":"command_lifecycle","command_uuid":steer,"state":state,"session_id":"s"});
        let result = json!({"type":"result","subtype":"success","is_error":false,"result":"ok","session_id":"s"});
        if started == Some(false) {
            feed(&mut n, &lifecycle("started"));
        }
        assert_eq!(feed(&mut n, &result).turn_end.map(|end| end.turn_id), Some("turn-1".to_owned()), "{started:?}");
        if started == Some(true) {
            feed(&mut n, &lifecycle("started"));
        }
        let done = feed(&mut n, &lifecycle("completed"));
        assert_eq!(done.steer.and_then(|report| report.taken), Some("turn-1".to_owned()), "{started:?}");
        assert!(done.records.is_empty(), "{started:?}: {:?}", done.records);
        n.begin_turn("turn-2");
        assert_eq!(n.active_turn_id(), "turn-2", "{started:?}");
        assert_eq!(feed(&mut n, &result).turn_end.map(|end| end.turn_id), Some("turn-2".to_owned()), "{started:?}");
    }
}

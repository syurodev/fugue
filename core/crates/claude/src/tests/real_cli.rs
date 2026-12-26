//! What the first trial with the real CLI showed and a scripted fake had hidden (FUG-660). The
//! frames are those of the CLI, cut to what matters, with made-up text.

use std::sync::{Arc, Mutex};

use fugue_vendor_contract::{CloseReason, Observation, Session};
use serde_json::{json, Value};

use super::normalizer;
use super::security::{Mask, SECRET};
use super::session::{config, input, open, spec, until, written, Dir};
use crate::{ClaudeAdapter, Normalizer};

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

//! Send now against the fake CLI: asked only of a process whose `system/init` listed the capability, in the exact
//! bytes of its contract, and a turn the CLI aborts for it goes on until the reply to the waiting messages.

use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_transcript::{Content, Item, Kind, Metadata};
use fugue_vendor_contract::{Admit, CloseReason, Observation, SendNow, Session, TurnEnd, TurnRef};

use serde_json::json;

use super::between_turns::feed;
use super::session::{input, open, until, written, Dir};
use crate::{ClaudeEvents, ClaudeSession};

pub(super) fn yes() -> Admit {
    Box::new(|| true)
}

/// A turn that runs after its `system/init`, with one message steered into it.
pub(super) async fn waiting(dir: &Dir, scenario: &str) -> (ClaudeSession, ClaudeEvents, TurnRef, String) {
    let (session, mut events) = open(dir, scenario).await;
    let turn = session.send(input("run it")).await.unwrap();
    until(&mut events, |o| o.init.is_some()).await;
    let token = session.steer(&turn, input("and this")).await.unwrap();
    (session, events, turn, token)
}

pub(super) async fn shut(session: ClaudeSession, mut events: ClaudeEvents) {
    session.close(CloseReason::UserRequest).await.unwrap();
    // The capability was the running process's.
    assert!(!session.offers_send_now());
    while events.recv().await.is_some() {}
}

#[tokio::test]
async fn a_cli_that_did_not_list_the_capability_is_never_asked() {
    for scenario in ["send-now-absent", "send-now-text", "send-now-numbers", "send-now-other"] {
        let dir = Dir::new();
        let (session, events, turn, token) = waiting(&dir, scenario).await;
        assert!(!session.offers_send_now(), "{scenario}");
        let refused = session.send_now(&turn, &token, yes()).await.unwrap_err();
        assert_eq!(refused.code(), Code::VendorUnsupported, "{scenario}");
        // To such a CLI it would be a stop.
        assert_eq!(written(&dir, "\"subtype\":\"interrupt\""), 0, "{scenario}");
        shut(session, events).await;
    }
}

#[tokio::test]
async fn the_request_names_the_one_message_and_the_answers_are_read() {
    let answers =
        [("send-now-nothing", SendNow::NothingWaiting), ("send-now-unknown", SendNow::Delivering), ("send-now-bare", SendNow::Delivering)];
    for (scenario, answer) in answers {
        let dir = Dir::new();
        let (session, events, turn, token) = waiting(&dir, scenario).await;
        assert!(session.offers_send_now());
        assert_eq!(session.send_now(&turn, &token, yes()).await.unwrap(), answer, "{scenario}");
        let line = dir.read("stdin.jsonl").lines().last().unwrap().to_owned();
        let id = line.split('"').find(|part| part.starts_with("req-send-now-")).unwrap().to_owned();
        let want = format!(
            r#"{{"type":"control_request","request_id":"{id}","request":{{"subtype":"interrupt","send_now":true,"message_uuid":"{token}"}}}}"#
        );
        assert_eq!(line, want);
        // Not a stop: the turn runs on.
        assert_eq!(session.running_turn(), Some(turn));
        shut(session, events).await;
    }
}

#[tokio::test]
async fn a_refusal_is_an_error_without_the_vendor_text() {
    let dir = Dir::new();
    let (session, events, turn, token) = waiting(&dir, "send-now-refused").await;
    let refused = session.send_now(&turn, &token, yes()).await.unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition);
    assert!(!refused.to_string().contains("vendor-secret-text"));
    shut(session, events).await;
}

// The clock is paused, so the wait for an answer passes by itself once nothing else can happen.
#[tokio::test]
async fn an_answer_that_never_comes_counts_as_delivering() {
    let dir = Dir::new();
    let (session, events, turn, token) = waiting(&dir, "send-now-mute").await;
    tokio::time::pause();
    let answer = tokio::time::timeout(Duration::from_secs(600), session.send_now(&turn, &token, yes())).await;
    tokio::time::resume();
    assert_eq!(answer.unwrap().unwrap(), SendNow::Delivering);
    shut(session, events).await;
}

/// Every observation up to the end of the turn.
pub(super) async fn to_the_end(events: &mut ClaudeEvents) -> (Vec<Observation>, TurnEnd) {
    // A turn that never ends fails the test instead of holding it.
    let Ok(seen) = tokio::time::timeout(Duration::from_secs(60), until(events, |o| o.turn_end.is_some())).await else {
        panic!("the turn never ended")
    };
    let end = seen.last().and_then(|o| o.turn_end.clone()).unwrap();
    (seen, end)
}

pub(super) fn taken(seen: &[Observation]) -> Vec<(&str, Option<&str>)> {
    seen.iter().filter_map(|o| o.steer.as_ref()).map(|r| (r.token.as_str(), r.taken.as_deref())).collect()
}

pub(super) fn records(seen: &[Observation]) -> impl Iterator<Item = &Item> {
    seen.iter().flat_map(|o| &o.records)
}

/// The latest revision of the call `toolu_1`: its status and its output.
fn call(seen: &[Observation]) -> (String, String) {
    let item = seen.iter().flat_map(|o| &o.updates).map(|u| &u.after).rfind(|item| item.id == "toolu_1").unwrap();
    match (&item.metadata, &item.content) {
        (Some(Metadata::ToolCall(meta)), Some(Content::ToolCall(content))) => (meta.status.clone(), content.output.clone()),
        other => panic!("no tool call: {other:?}"),
    }
}

#[tokio::test]
async fn the_turn_aborted_for_the_message_goes_on_until_the_reply_to_it() {
    let dir = Dir::new();
    let (session, mut events, turn, token) = waiting(&dir, "send-now-stopped").await;
    assert_eq!(session.send_now(&turn, &token, yes()).await.unwrap(), SendNow::Stopped);
    let (seen, end) = to_the_end(&mut events).await;
    assert_eq!((end.turn_id.as_str(), end.outcome.as_str()), (turn.id.as_str(), "completed"));
    assert_eq!(seen.iter().filter(|o| o.turn_end.is_some()).count(), 1);
    assert!(taken(&seen).iter().all(|(t, at)| *t == token && *at == Some(turn.id.as_str())), "{seen:?}");
    // Both results count: two usage items of the one turn, under two ids.
    let usage: Vec<(&str, &str)> =
        records(&seen).filter(|item| item.kind == Kind::Usage).map(|item| (item.id.as_str(), item.turn_id.as_str())).collect();
    assert_eq!(usage.len(), 2);
    assert_ne!(usage[0].0, usage[1].0);
    assert!(usage.iter().all(|(_, at)| *at == turn.id), "{usage:?}");
    assert!(records(&seen).all(|item| item.turn_id == turn.id), "{seen:?}");
    shut(session, events).await;
}

#[tokio::test]
async fn two_waiting_messages_are_answered_in_the_one_turn() {
    let dir = Dir::new();
    let (session, mut events, turn, first) = waiting(&dir, "send-now-stopped").await;
    let second = session.steer(&turn, input("and that")).await.unwrap();
    session.send_now(&turn, &first, yes()).await.unwrap();
    let (seen, end) = to_the_end(&mut events).await;
    assert_eq!((end.turn_id.as_str(), end.outcome.as_str()), (turn.id.as_str(), "completed"));
    let mut reports = taken(&seen);
    reports.dedup();
    let at = Some(turn.id.as_str());
    assert!(reports.iter().all(|(_, taken)| *taken == at), "{reports:?}");
    assert!(reports.iter().any(|(t, _)| *t == first) && reports.iter().any(|(t, _)| *t == second));
    // The replays are the CLI's: neither becomes a message, whatever text it joined.
    assert!(records(&seen).all(|item| item.kind != Kind::UserMessage), "{seen:?}");
    shut(session, events).await;
}

#[tokio::test]
async fn a_permission_is_asked_in_the_turn_that_goes_on_and_it_can_be_stopped() {
    let dir = Dir::new();
    let (session, mut events, turn, token) = waiting(&dir, "send-now-ask").await;
    session.send_now(&turn, &token, yes()).await.unwrap();
    let seen = until(&mut events, |o| o.server_request.is_some()).await;
    assert!(seen.iter().all(|o| o.turn_end.is_none()), "{seen:?}");
    assert_eq!(session.running_turn(), Some(turn.clone()));
    session.interrupt(&turn).await.unwrap();
    let (_, end) = to_the_end(&mut events).await;
    // The same subtype as the first abort: a Stop, and no message keeps the turn going.
    assert_eq!((end.turn_id, end.failure_code.as_str()), (turn.id, "error_during_execution"));
    assert_eq!(session.running_turn(), None);
    shut(session, events).await;
}

#[tokio::test]
async fn a_stop_of_the_reply_to_the_message_ends_the_turn() {
    let dir = Dir::new();
    let (session, mut events, turn, token) = waiting(&dir, "send-now-held").await;
    session.send_now(&turn, &token, yes()).await.unwrap();
    until(&mut events, |o| o.steer.is_some()).await;
    session.interrupt(&turn).await.unwrap();
    let (_, end) = to_the_end(&mut events).await;
    assert_eq!((end.outcome.as_str(), end.failure_code.as_str()), ("failed", "error_during_execution"));
    shut(session, events).await;
}

#[tokio::test]
async fn a_turn_with_no_message_left_to_take_ends() {
    for scenario in ["send-now-lost", "send-now-refuses"] {
        let dir = Dir::new();
        let (session, mut events, turn, token) = waiting(&dir, scenario).await;
        session.send_now(&turn, &token, yes()).await.unwrap();
        let (seen, end) = to_the_end(&mut events).await;
        assert_eq!((end.turn_id, end.outcome.as_str()), (turn.id, "interrupted"), "{scenario}");
        assert_eq!(taken(&seen), [(token.as_str(), None)], "{scenario}");
        assert_eq!(session.running_turn(), None);
        shut(session, events).await;
    }
}

#[tokio::test]
async fn a_call_cut_off_for_the_message_does_not_read_as_refused_by_the_user() {
    let dir = Dir::new();
    let (session, mut events, turn, token) = waiting(&dir, "send-now-bash").await;
    session.send_now(&turn, &token, yes()).await.unwrap();
    let (seen, _) = to_the_end(&mut events).await;
    let (status, output) = call(&seen);
    assert_eq!((status.as_str(), output.as_str()), ("unknown", "Stopped so your waiting message could be sent. It may have run in part."));
    shut(session, events).await;
}

/// A result of another kind is no abort, and only one result reads as it.
#[tokio::test]
async fn any_other_end_of_the_turn_still_reads_as_failed() {
    for (scenario, code) in [("send-now-other-result", "error_max_turns"), ("send-now-fails-after", "error_during_execution")] {
        let dir = Dir::new();
        let (session, mut events, turn, token) = waiting(&dir, scenario).await;
        session.send_now(&turn, &token, yes()).await.unwrap();
        let (_, end) = to_the_end(&mut events).await;
        assert_eq!((end.outcome.as_str(), end.failure_code.as_str()), ("failed", code), "{scenario}");
        shut(session, events).await;
    }
}

#[tokio::test]
async fn a_later_list_without_the_capability_ends_the_offer() {
    let dir = Dir::new();
    let (session, mut events, turn, token) = waiting(&dir, "send-now-once").await;
    assert!(session.offers_send_now());
    session.send_now(&turn, &token, yes()).await.unwrap();
    to_the_end(&mut events).await;
    assert!(!session.offers_send_now());
    shut(session, events).await;
}

/// Looked at again once the writer is free: after a Stop, or after the wait was given up, nothing is written.
// The clock is paused, so the wait for the writer passes by itself once nothing else can happen.
#[tokio::test]
async fn a_request_that_waited_too_long_for_the_writer_is_never_written() {
    let dir = Dir::new();
    let (session, events, turn, token) = waiting(&dir, "send-now-mute").await;
    let held = session.writer_held().lock_owned().await;
    tokio::time::pause();
    let answer = tokio::time::timeout(Duration::from_secs(600), session.send_now(&turn, &token, yes())).await;
    tokio::time::resume();
    // Never written, so it is no press without an answer.
    assert_eq!(answer.unwrap().unwrap_err().to_string(), fugue_vendor_contract::turn_not_running().to_string());
    drop(held);
    // A line written later than that one shows that the writer went on.
    session.set_model("opus").await.unwrap_err();
    assert_eq!(written(&dir, "\"send_now\":true"), 0);
    shut(session, events).await;
}

#[tokio::test]
async fn a_turn_that_fails_after_delivering_still_reads_as_failed() {
    let dir = Dir::new();
    let (session, mut events, turn, token) = waiting(&dir, "send-now-delivering").await;
    assert_eq!(session.send_now(&turn, &token, yes()).await.unwrap(), SendNow::Delivering);
    let (_, end) = to_the_end(&mut events).await;
    assert_eq!((end.outcome.as_str(), end.failure_code.as_str()), ("failed", "error_during_execution"));
    shut(session, events).await;
}

/// The mark is of one turn: an abort of another one is a failure.
#[test]
fn a_mark_of_another_turn_says_nothing_of_this_one() {
    let mut n = super::normalizer();
    n.begin_turn("turn-1");
    n.register_steer("turn-2", "steer-1");
    let answer = json!({"type": "control_response", "response": {"subtype": "success", "request_id": "req-send-now-1",
        "response": {"send_now": "stopped"}}});
    feed(&mut n, &answer);
    n.begin_turn("turn-2");
    let result = json!({"type": "result", "subtype": "error_during_execution", "is_error": true});
    assert_eq!(feed(&mut n, &result).turn_end.unwrap().outcome, "failed");
}

/// The host's last word, asked under the write lock: a request it no longer wants is not written.
#[tokio::test]
async fn a_request_the_host_no_longer_wants_is_never_written() {
    let dir = Dir::new();
    let (session, events, turn, token) = waiting(&dir, "send-now-mute").await;
    let refused = session.send_now(&turn, &token, Box::new(|| false)).await.unwrap_err();
    assert_eq!(refused.to_string(), fugue_vendor_contract::turn_not_running().to_string());
    assert_eq!(written(&dir, "\"send_now\":true"), 0);
    shut(session, events).await;
}

/// Send now during `/compact`: the CLI aborts the compaction and ends its command with a success result before it
/// takes the message. The turn goes on until the answer to it.
#[tokio::test]
async fn send_now_during_a_compaction_keeps_the_turn_for_the_waiting_message() {
    let dir = Dir::new();
    let (session, mut events, turn, token) = waiting(&dir, "send-now-compact").await;
    assert_eq!(session.send_now(&turn, &token, yes()).await.unwrap(), SendNow::Stopped);
    let (seen, end) = to_the_end(&mut events).await;
    assert_eq!((end.turn_id.as_str(), end.outcome.as_str()), (turn.id.as_str(), "completed"));
    assert!(records(&seen).all(|item| item.turn_id == turn.id), "{seen:?}");
    let said: Vec<&Item> = records(&seen).filter(|item| item.kind == Kind::AssistantMessage).collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(matches!(&said[0].content, Some(Content::AssistantMessage(content)) if content.text == "on it"), "{said:?}");
    let reports = taken(&seen);
    assert!(!reports.is_empty() && reports.iter().all(|report| *report == (token.as_str(), Some(turn.id.as_str()))), "{reports:?}");
    let row = seen.iter().flat_map(|o| &o.updates).rfind(|update| matches!(update.after.content, Some(Content::Notice(_))));
    assert!(matches!(row.and_then(|update| update.after.content.as_ref()), Some(Content::Notice(c)) if c.text == "Compaction stopped."));
    assert_eq!(session.running_turn(), None);
    shut(session, events).await;
}

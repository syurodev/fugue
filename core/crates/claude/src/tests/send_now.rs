//! Send now against the fake CLI: asked only of a process whose `system/init` listed the capability, in the exact
//! bytes of its contract, and a turn the CLI aborts for it ends as interrupted and not as failed.

use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{CloseReason, SendNow, Session, TurnEnd, TurnRef};

use super::session::{input, open, until, written, Dir};
use crate::{ClaudeEvents, ClaudeSession};

/// A turn that runs after its `system/init`, with one message steered into it.
async fn waiting(dir: &Dir, scenario: &str) -> (ClaudeSession, ClaudeEvents, TurnRef, String) {
    let (session, mut events) = open(dir, scenario).await;
    let turn = session.send(input("run it")).await.unwrap();
    until(&mut events, |o| o.init.is_some()).await;
    let token = session.steer(&turn, input("and this")).await.unwrap();
    (session, events, turn, token)
}

async fn ended(events: &mut ClaudeEvents) -> TurnEnd {
    until(events, |o| o.turn_end.is_some()).await.pop().and_then(|o| o.turn_end).unwrap()
}

async fn shut(session: ClaudeSession, mut events: ClaudeEvents) {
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
        let refused = session.send_now(&turn, &token).await.unwrap_err();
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
        assert_eq!(session.send_now(&turn, &token).await.unwrap(), answer, "{scenario}");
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
    let refused = session.send_now(&turn, &token).await.unwrap_err();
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
    let answer = tokio::time::timeout(Duration::from_secs(600), session.send_now(&turn, &token)).await;
    tokio::time::resume();
    assert_eq!(answer.unwrap().unwrap(), SendNow::Delivering);
    shut(session, events).await;
}

#[tokio::test]
async fn a_turn_aborted_for_the_message_ends_as_interrupted() {
    let dir = Dir::new();
    let (session, mut events, turn, token) = waiting(&dir, "send-now-stopped").await;
    assert_eq!(session.send_now(&turn, &token).await.unwrap(), SendNow::Stopped);
    let end = ended(&mut events).await;
    assert_eq!((end.turn_id, end.outcome.as_str()), (turn.id, "interrupted"));
    assert_eq!((end.failure, end.failure_code.as_str()), (Default::default(), ""));
    // The aborted turn does not lose the message: the CLI takes it in a turn of its own.
    let report = until(&mut events, |o| o.steer.is_some()).await.pop().and_then(|o| o.steer).unwrap();
    assert_eq!(report.token, token);
    assert!(report.taken.is_some_and(|taken| taken.starts_with("vendor-")));
    shut(session, events).await;
}

#[tokio::test]
async fn a_turn_that_fails_after_delivering_still_reads_as_failed() {
    let dir = Dir::new();
    let (session, mut events, turn, token) = waiting(&dir, "send-now-delivering").await;
    assert_eq!(session.send_now(&turn, &token).await.unwrap(), SendNow::Delivering);
    let end = ended(&mut events).await;
    assert_eq!((end.outcome.as_str(), end.failure_code.as_str()), ("failed", "error_during_execution"));
    shut(session, events).await;
}

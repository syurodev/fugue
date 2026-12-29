//! A turn the CLI begins by itself (FUG-695): told at the start of its first message, stopped as interrupted, and
//! never mistaken for a turn of the host.

use fugue_transcript::Kind;
use fugue_vendor_contract::{turn_not_running, Observation, Session, TurnRef};
use serde_json::{json, Value};

use super::between_turns::{feed, result};
use super::normalizer;
use super::send_now::shut;
use super::session::{input, open, until, written, Dir};
use crate::Normalizer;

const FIRST: &str = "11111111-1111-4111-8111-111111111111";
const SECOND: &str = "22222222-2222-4222-8222-222222222222";

fn starts(uuid: &str, parent: Value) -> Value {
    json!({"type":"stream_event","uuid":uuid,"parent_tool_use_id":parent,
        "event":{"type":"message_start","message":{"id":"m-own","model":"opus"}}})
}

fn aborted() -> Value {
    json!({"type":"result","subtype":"error_during_execution","is_error":true,"uuid":"r-own","usage":{}})
}

fn ended() -> Normalizer {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    feed(&mut n, &result());
    n
}

fn outcome(observation: &Observation) -> (&str, &str) {
    let end = observation.turn_end.as_ref().unwrap();
    (end.turn_id.as_str(), end.outcome.as_str())
}

#[test]
fn a_turn_of_the_cli_is_told_once_at_the_start_of_its_message() {
    let mut n = ended();
    let own = format!("vendor-{FIRST}");
    assert_eq!(feed(&mut n, &starts(FIRST, Value::Null)).own_turn.as_deref(), Some(own.as_str()));
    assert_eq!(n.own_turn(), own);
    // A later message of the same turn begins no other.
    assert_eq!(feed(&mut n, &starts(SECOND, Value::Null)).own_turn, None);
    feed(&mut n, &result());
    assert_eq!(n.own_turn(), "");
    // Several background tasks: the next is a turn of its own.
    assert_eq!(feed(&mut n, &starts(SECOND, Value::Null)).own_turn, Some(format!("vendor-{SECOND}")));
}

#[test]
fn a_message_of_a_subagent_or_of_a_turn_of_the_host_begins_no_own_turn() {
    let mut n = ended();
    assert_eq!(feed(&mut n, &starts(FIRST, json!("toolu_1"))).own_turn, None);
    n.begin_turn("turn-2");
    assert_eq!(feed(&mut n, &starts(FIRST, Value::Null)).own_turn, None);
}

#[test]
fn the_abort_of_an_own_turn_is_interrupted_only_when_a_stop_asked_for_it() {
    let own = format!("vendor-{FIRST}");
    for (stop, expected) in [(true, "interrupted"), (false, "failed")] {
        let mut n = ended();
        feed(&mut n, &starts(FIRST, Value::Null));
        if stop {
            n.note_stop(&own, true);
        }
        let observation = feed(&mut n, &aborted());
        assert_eq!(outcome(&observation), (own.as_str(), expected));
        assert!(observation.records.iter().all(|item| item.kind != Kind::Notice), "{observation:?}");
    }
    // Finished before the Stop reached it.
    let mut n = ended();
    feed(&mut n, &starts(FIRST, Value::Null));
    n.note_stop(&own, true);
    assert_eq!(outcome(&feed(&mut n, &result())), (own.as_str(), "completed"));
}

#[test]
fn a_message_cancelled_behind_an_own_turn_ends_its_turn_and_the_own_one_is_interrupted() {
    let mut n = ended();
    let own = format!("vendor-{FIRST}");
    feed(&mut n, &starts(FIRST, Value::Null));
    n.begin_turn("turn-2");
    n.register_send("turn-2", "u-2");
    assert!(n.note_stop("turn-2", true), "the waiting message is to be cancelled");
    let cancelled = feed(&mut n, &json!({"type":"command_lifecycle","command_uuid":"u-2","state":"cancelled"}));
    assert_eq!(outcome(&cancelled), ("turn-2", "interrupted"));
    assert!(cancelled.turn_end.unwrap().undelivered, "the CLI never read the message");
    assert_eq!(n.own_turn(), own);
    assert_eq!(outcome(&feed(&mut n, &aborted())), (own.as_str(), "interrupted"));
}

#[test]
fn a_message_cancelled_after_the_own_turn_ended_by_itself_still_ends_its_turn() {
    let mut n = ended();
    feed(&mut n, &starts(FIRST, Value::Null));
    n.begin_turn("turn-2");
    n.register_send("turn-2", "u-2");
    n.note_stop("turn-2", true);
    // Over before the interrupt was read.
    feed(&mut n, &result());
    assert_eq!(n.own_turn(), "");
    // Pressed again, with no own turn left.
    n.note_stop("turn-2", true);
    let cancelled = feed(&mut n, &json!({"type":"command_lifecycle","command_uuid":"u-2","state":"cancelled"}));
    assert_eq!(outcome(&cancelled), ("turn-2", "interrupted"));
}

/// The clock is paused only once the message is dropped, so the limit passes by itself.
#[tokio::test]
async fn a_stop_waits_for_the_own_turn_behind_the_dropped_message_and_ends_the_session_when_it_stays() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "own-turn-deaf").await;
    session.send(input("start it")).await.unwrap();
    until(&mut events, |o| o.own_turn.is_some()).await;
    let next = session.send(input("and this")).await.unwrap();
    let dropped = async {
        until(&mut events, |o| o.turn_end.as_ref().is_some_and(|end| end.turn_id == next.id)).await;
        tokio::time::pause();
    };
    let (stopped, ()) = tokio::join!(session.interrupt(&next), dropped);
    tokio::time::resume();
    assert_eq!(stopped.unwrap_err().to_string(), "deadline_exceeded: turn interrupt timed out; session stopped");
    shut(session, events).await;
}

#[tokio::test]
async fn a_stop_ends_the_turn_the_cli_began_by_itself() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "own-turn").await;
    session.send(input("start it")).await.unwrap();
    let seen = until(&mut events, |o| o.own_turn.is_some()).await;
    let own = TurnRef { id: seen.last().unwrap().own_turn.clone().unwrap() };
    assert_eq!((session.own_turn(), session.running_turn()), (Some(own.clone()), None));

    session.interrupt(&own).await.unwrap();
    let seen = until(&mut events, |o| o.turn_end.is_some()).await;
    assert_eq!(outcome(seen.last().unwrap()), (own.id.as_str(), "interrupted"));
    assert_eq!(session.own_turn(), None);
    // Over: a late Stop writes nothing.
    assert_eq!(session.interrupt(&own).await.unwrap_err().to_string(), turn_not_running().to_string());
    assert_eq!(written(&dir, "\"subtype\":\"interrupt\""), 1);
    shut(session, events).await;
}

#[tokio::test]
async fn a_stop_of_an_own_turn_does_not_reach_a_message_sent_during_it() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "own-turn").await;
    session.send(input("start it")).await.unwrap();
    let seen = until(&mut events, |o| o.own_turn.is_some()).await;
    let own = TurnRef { id: seen.last().unwrap().own_turn.clone().unwrap() };
    let next = session.send(input("and this")).await.unwrap();
    assert_eq!(session.interrupt(&own).await.unwrap_err().to_string(), turn_not_running().to_string());
    assert_eq!(written(&dir, "\"subtype\":\"interrupt\""), 0);

    // The Stop of the message takes both.
    session.interrupt(&next).await.unwrap();
    let mut ends = Vec::new();
    until(&mut events, |o| {
        ends.extend(o.turn_end.as_ref().map(|end| (end.turn_id.clone(), end.outcome.clone())));
        ends.len() == 2
    })
    .await;
    assert_eq!(ends, [(next.id, "interrupted".to_owned()), (own.id, "interrupted".to_owned())]);
    assert_eq!(written(&dir, "\"cancel_queued\":true"), 1);
    shut(session, events).await;
}

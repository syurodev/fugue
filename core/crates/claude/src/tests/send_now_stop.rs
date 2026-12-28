//! A Stop, or a vault lock, which stops the same way, while a message waits: the CLI cancels it and the turn ends once,
//! whenever the Stop lands. What the Stop of a CLI that cannot cancel leaves to happen. And the calls a Stop leaves
//! without a result.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_transcript::{Content, Kind, Metadata};
use fugue_vendor_contract::{turn_not_running, Observation, SendNow, Session, TurnRef};
use serde_json::{json, Value};

use super::between_turns::feed;
use super::send_now::{records, shut, taken, to_the_end, waiting, yes};
use super::session::{input, until, written, Dir};
use crate::{ClaudeEvents, Normalizer};

const CANCELS: &str = "\"cancel_queued\":true";

/// Until the CLI has read `needle`; a write that never comes fails the test instead of holding it.
async fn wait_written(dir: &Dir, needle: &str) {
    let read = async {
        while written(dir, needle) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(60), read).await.is_ok(), "never written: {needle}");
}

#[derive(Clone, Copy)]
enum Press {
    None,
    /// Stop is pressed before the CLI answered the request.
    Unanswered,
    Answered,
    /// Stop is pressed after the result of the abort that was asked for.
    Aborted,
}

/// Stops the turn at that moment; what was seen up to its end, and what came after.
async fn stopped(scenario: &str, press: Press) -> (usize, Vec<Observation>, Vec<Observation>, TurnRef, String) {
    let dir = Dir::new();
    let (session, mut events, turn, token) = waiting(&dir, scenario).await;
    let session = Arc::new(session);
    let mut seen = Vec::new();
    let asked = (!matches!(press, Press::None)).then(|| {
        let (session, turn, token) = (Arc::clone(&session), turn.clone(), token.clone());
        tokio::spawn(async move { session.send_now(&turn, &token, yes()).await })
    });
    match (press, asked) {
        (Press::Unanswered, _) => {
            wait_written(&dir, "\"send_now\":true").await;
        }
        (_, Some(asked)) => assert_eq!(asked.await.unwrap().unwrap(), SendNow::Stopped),
        _ => {}
    }
    if matches!(press, Press::Aborted) {
        seen = until(&mut events, |o| o.records.iter().any(|item| item.kind == Kind::Usage)).await;
        assert!(seen.iter().all(|o| o.turn_end.is_none()), "{seen:?}");
    }
    session.interrupt(&turn).await.unwrap();
    seen.extend(to_the_end(&mut events).await.0);
    assert_eq!(session.running_turn(), None, "{scenario}");
    // Counted before the session is closed, whose own stop cancels too.
    let cancels = written(&dir, CANCELS);
    let after = rest(Arc::into_inner(session).unwrap(), events).await;
    (cancels, seen, after, turn, token)
}

/// What the CLI still says, up to the end of the session.
async fn rest(session: crate::ClaudeSession, mut events: ClaudeEvents) -> Vec<Observation> {
    // The fake says all it has to before it reads again: a refused request is read after it.
    session.set_model("opus").await.ok();
    session.close(fugue_vendor_contract::CloseReason::UserRequest).await.unwrap();
    let mut seen = Vec::new();
    while let Some(observation) = events.recv().await {
        seen.push(observation);
    }
    seen
}

fn end(seen: &[Observation]) -> (&str, &str) {
    let end = seen.iter().find_map(|o| o.turn_end.as_ref()).unwrap();
    (end.turn_id.as_str(), end.outcome.as_str())
}

#[tokio::test]
async fn a_stop_cancels_the_waiting_message_and_ends_the_turn_once_whenever_it_lands() {
    // The scenario, the moment, the outcome the CLI's last word gives, whether it began to take the message.
    let moments = [
        ("send-now-stop-first", Press::Unanswered, "failed", true),
        ("send-now-answered", Press::Answered, "failed", true),
        ("send-now-late-stop", Press::Aborted, "failed", true),
        ("send-now-late-drop", Press::Aborted, "interrupted", false),
        ("send-now-plain", Press::None, "failed", false),
        ("send-now-plain-late-cancel", Press::None, "interrupted", false),
    ];
    for (scenario, press, outcome, began) in moments {
        let (cancels, seen, after, turn, token) = stopped(scenario, press).await;
        assert_eq!(cancels, 1, "{scenario}");
        assert_eq!(end(&seen), (turn.id.as_str(), outcome), "{scenario}");
        let ends = seen.iter().chain(&after).filter(|o| o.turn_end.is_some()).count();
        assert_eq!(ends, 1, "{scenario}: {after:?}");
        // No turn of the vendor's own, and nothing outside the stopped one.
        assert!(records(&seen).chain(records(&after)).all(|item| item.turn_id == turn.id), "{scenario}: {seen:?} {after:?}");
        let reports = taken(&seen);
        let at = began.then_some(turn.id.as_str());
        assert!(!reports.is_empty() && reports.iter().all(|report| *report == (token.as_str(), at)), "{scenario}: {reports:?}");
        let usage = records(&seen).filter(|item| item.kind == Kind::Usage).count();
        assert_eq!(usage, if began { 2 } else { 1 }, "{scenario}");
    }
}

/// The CLI cancels the waiting messages before it ends what it was doing: that ends no turn, and what it was
/// doing lands in the turn.
#[tokio::test]
async fn a_cancel_that_comes_before_the_aborted_result_does_not_end_the_turn() {
    for (scenario, two) in [("send-now-plain", false), ("send-now-plain", true), ("send-now-plain-bash", true)] {
        let dir = Dir::new();
        let (session, mut events, turn, first) = waiting(&dir, scenario).await;
        let mut tokens = vec![first];
        if two {
            tokens.push(session.steer(&turn, input("and that")).await.unwrap());
        }
        session.interrupt(&turn).await.unwrap();
        assert_eq!(written(&dir, CANCELS), 1, "{scenario}");
        let seen = to_the_end(&mut events).await.0;
        assert_eq!(end(&seen), (turn.id.as_str(), "failed"), "{scenario}");
        let dropped: Vec<(&str, Option<&str>)> = tokens.iter().map(|token| (token.as_str(), None)).collect();
        assert_eq!(taken(&seen), dropped, "{scenario}");
        assert_eq!(records(&seen).filter(|item| item.kind == Kind::Usage).count(), 1, "{scenario}");
        if scenario == "send-now-plain-bash" {
            let call = seen.iter().flat_map(|o| &o.updates).rfind(|update| update.after.id == "toolu_1");
            let status = call.and_then(|update| match &update.after.metadata {
                Some(Metadata::ToolCall(meta)) => Some(meta.status.as_str()),
                _ => None,
            });
            assert!(status.is_some_and(|status| status != "pending"), "{status:?}");
        } else {
            assert!(records(&seen).any(|item| item.kind == Kind::AssistantMessage && item.turn_id == turn.id), "{seen:?}");
        }
        let after = rest(session, events).await;
        assert!(after.iter().all(|o| o.turn_end.is_none() && o.records.is_empty()), "{scenario}: {after:?}");
    }
}

/// A CLI that did not say it can cancel is stopped as before: it answers the waiting message in a turn of its own.
#[tokio::test]
async fn a_cli_that_cannot_cancel_is_stopped_plainly_and_answers_the_message_afterwards() {
    let dir = Dir::new();
    let (session, mut events, turn, token) = waiting(&dir, "send-now-no-cancel").await;
    session.interrupt(&turn).await.unwrap();
    assert_eq!(end(&to_the_end(&mut events).await.0), (turn.id.as_str(), "failed"));
    let (seen, late) = to_the_end(&mut events).await;
    assert_eq!(late.turn_id, format!("vendor-{token}"), "{seen:?}");
    assert_eq!(written(&dir, "cancel_queued"), 0);
    shut(session, events).await;
    for scenario in ["send-now-cancel-text", "send-now-cancel-numbers", "send-now-cancel-other"] {
        let dir = Dir::new();
        let (session, events, turn, _) = waiting(&dir, scenario).await;
        session.interrupt(&turn).await.unwrap();
        assert_eq!(written(&dir, "cancel_queued"), 0, "{scenario}");
        shut(session, events).await;
    }
}

#[tokio::test]
async fn no_message_goes_into_a_turn_after_its_stop_was_written() {
    let dir = Dir::new();
    let (session, mut events) = super::session::open(&dir, "hang").await;
    let turn = session.send(input("run it")).await.unwrap();
    let session = Arc::new(session);
    let (asking, stopping) = (Arc::clone(&session), turn.clone());
    let stop = tokio::spawn(async move { asking.interrupt(&stopping).await });
    wait_written(&dir, "\"subtype\":\"interrupt\"").await;
    let users = written(&dir, "\"type\":\"user\"");
    let refused = session.steer(&turn, input("and this")).await.unwrap_err();
    assert_eq!((refused.code(), refused.to_string()), (turn_not_running().code(), turn_not_running().to_string()));
    assert_ne!(refused.code(), Code::Internal);
    assert_eq!(written(&dir, "\"type\":\"user\""), users);
    stop.abort();
    session.close(fugue_vendor_contract::CloseReason::UserRequest).await.unwrap();
    while events.recv().await.is_some() {}
}

#[test]
fn a_stop_cancels_only_what_waits_and_only_for_a_cli_that_can() {
    let mut n = super::normalizer();
    n.begin_turn("turn-1");
    assert!(!n.note_stop("turn-1", true));
    n.register_steer("turn-1", "steer-1");
    assert!(!n.note_stop("turn-1", false));
    assert!(n.note_stop("turn-1", true));
}

/// A turn in which the CLI says it aborts for a waiting message.
fn hurried() -> Normalizer {
    let mut n = super::normalizer();
    n.begin_turn("turn-1");
    n.register_steer("turn-1", "steer-1");
    feed(
        &mut n,
        &json!({"type": "control_response", "response": {"subtype": "success", "request_id": "req-send-now-1",
        "response": {"send_now": "stopped"}}}),
    );
    n
}

fn call(n: &mut Normalizer, parent: Option<&str>, id: &str, name: &str) -> Observation {
    let input = json!({"command": "sleep 30", "description": "job", "prompt": "wait", "subagent_type": "general-purpose"});
    let mut frame = json!({"type": "assistant", "uuid": format!("a-{id}"), "message": {"id": format!("m-{id}"), "role": "assistant",
        "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}});
    frame["parent_tool_use_id"] = json!(parent);
    feed(n, &frame)
}

fn ended(n: &mut Normalizer, parent: Option<&str>, id: &str, how: &str) -> Observation {
    let mut frame = json!({"type": "user", "uuid": format!("u-{id}"), "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": id, "is_error": true, "content": "The user does not want this."}]},
        "tool_result_meta": [{"id": id, "non_execution_kind": "user-rejected", "call_ended": how}]});
    frame["parent_tool_use_id"] = json!(parent);
    feed(n, &frame)
}

/// The status and output of the newest revision of `id` in `observation`.
fn revised(observation: &Observation, id: &str) -> (String, String) {
    let item = &observation.updates.iter().rfind(|update| update.after.id == id).unwrap().after;
    match (&item.metadata, &item.content) {
        (Some(Metadata::ToolCall(meta)), Some(Content::ToolCall(content))) => (meta.status.clone(), content.output.clone()),
        (Some(Metadata::Subagent(meta)), Some(Content::Subagent(content))) => (meta.status.clone(), content.result.clone()),
        other => panic!("no call: {other:?}"),
    }
}

const NOT_RUN: &str = "Not run: Claude stopped so your waiting message could be sent.";
const CUT: &str = "Stopped so your waiting message could be sent. It may have run in part.";

fn started() -> Value {
    json!({"type": "system", "subtype": "task_started", "task_id": "agent-1", "tool_use_id": "toolu_a", "description": "job"})
}

#[test]
fn a_call_that_never_ran_says_so() {
    let mut n = hurried();
    call(&mut n, None, "toolu_1", "Bash");
    let seen = ended(&mut n, None, "toolu_1", "stopped_before_run");
    assert_eq!(revised(&seen, "toolu_1"), ("unknown".to_owned(), NOT_RUN.to_owned()));
}

#[test]
fn a_subagent_and_its_call_cut_off_for_a_message_do_not_read_as_refused() {
    let mut n = hurried();
    call(&mut n, None, "toolu_a", "Agent");
    feed(&mut n, &started());
    call(&mut n, Some("toolu_a"), "toolu_n", "Bash");
    let nested = ended(&mut n, Some("toolu_a"), "toolu_n", "stopped_during_run");
    assert_eq!(revised(&nested, "toolu_n"), ("unknown".to_owned(), CUT.to_owned()));
    let whole = ended(&mut n, None, "toolu_a", "stopped_during_run");
    assert_eq!(revised(&whole, "toolu_a"), ("unknown".to_owned(), CUT.to_owned()));
}

/// A killed foreground subagent: the CLI gives its open call no result.
#[test]
fn a_call_of_a_subagent_that_ended_without_its_result_is_not_left_running() {
    for stop_for_send in [true, false] {
        let mut n = if stop_for_send { hurried() } else { super::normalizer() };
        if !stop_for_send {
            n.begin_turn("turn-1");
        }
        call(&mut n, None, "toolu_a", "Agent");
        feed(&mut n, &started());
        call(&mut n, Some("toolu_a"), "toolu_n", "Bash");
        let seen = ended(&mut n, None, "toolu_a", "stopped_during_run");
        assert_eq!(revised(&seen, "toolu_n").0, "unknown", "{stop_for_send}");
    }
}

/// The cancel of the queued messages is a Stop too: nothing is steered or asked after it.
#[tokio::test]
async fn a_queued_interrupt_is_noted_as_a_stop_before_it_is_written() {
    let dir = Dir::new();
    let (session, events, turn, _) = waiting(&dir, "send-now-deaf").await;
    let session = Arc::new(session);
    let (asking, stopping) = (Arc::clone(&session), turn.clone());
    let stop = tokio::spawn(async move { asking.interrupt_cancel_queued(&stopping).await });
    wait_written(&dir, CANCELS).await;
    let refused = session.steer(&turn, input("too late")).await.unwrap_err();
    assert_eq!(refused.to_string(), turn_not_running().to_string());
    stop.abort();
    session.close(fugue_vendor_contract::CloseReason::UserRequest).await.unwrap();
    drop(events);
}

fn status(status: Option<&str>, more: Value) -> Value {
    let mut frame = json!({"type": "system", "subtype": "status", "status": status, "uuid": "s-1"});
    for (key, value) in more.as_object().into_iter().flatten() {
        frame[key] = value.clone();
    }
    frame
}

/// The code and words of the newest revision of the compaction's row.
fn compaction_row(observation: &Observation) -> Option<(String, String)> {
    observation.updates.iter().rev().find_map(|update| match (&update.after.metadata, &update.after.content) {
        (Some(Metadata::Notice(meta)), Some(Content::Notice(notice))) => Some((meta.code.clone(), notice.text.clone())),
        _ => None,
    })
}

/// The CLI has not been seen to do this: an aborted result for a compaction it said nothing of. The row is closed
/// with it all the same, and the turn goes on.
#[test]
fn an_aborted_result_assumed_without_its_status_closes_the_compaction_and_not_the_turn() {
    let mut n = hurried();
    feed(&mut n, &status(Some("compacting"), json!({})));
    let seen = feed(&mut n, &json!({"type": "result", "subtype": "error_during_execution", "is_error": true}));
    assert!(seen.turn_end.is_none(), "{seen:?}");
    assert_eq!(compaction_row(&seen).map(|row| row.0).as_deref(), Some("compact_failed"));
}

fn success() -> Value {
    json!({"type": "result", "subtype": "success", "is_error": false, "result": ""})
}

fn aborted_compaction() -> Value {
    status(None, json!({"compact_result": "failed", "compact_error": "API Error: Request was aborted."}))
}

/// Stop after the success result that ended an aborted `/compact`: the message is still waiting and is cancelled.
#[test]
fn a_stop_after_send_now_ended_a_compaction_cancels_the_message_and_ends_the_turn_once() {
    let mut n = super::normalizer();
    n.begin_turn("turn-1");
    feed(&mut n, &status(Some("compacting"), json!({})));
    n.register_steer("turn-1", "steer-1");
    feed(
        &mut n,
        &json!({"type": "control_response", "response": {"subtype": "success", "request_id": "req-send-now-1",
        "response": {"send_now": "stopped"}}}),
    );
    feed(&mut n, &aborted_compaction());
    assert!(feed(&mut n, &success()).turn_end.is_none());
    assert!(n.note_stop("turn-1", true));
    let seen = feed(&mut n, &json!({"type": "command_lifecycle", "command_uuid": "steer-1", "state": "cancelled"}));
    let end = seen.turn_end.map(|end| (end.turn_id, end.outcome));
    assert_eq!(end, Some(("turn-1".to_owned(), "interrupted".to_owned())));
}

/// A `success` that raced with the press ends the turn: nothing was aborted. So does the `success` of a compaction
/// that succeeded, or that failed for a reason of its own.
#[test]
fn a_success_that_raced_with_send_now_ends_the_turn() {
    for ended in [None, Some(json!({"compact_result": "success"})), Some(json!({"compact_result": "failed", "compact_error": "no room"}))] {
        let mut n = hurried();
        if let Some(how) = &ended {
            feed(&mut n, &status(Some("compacting"), json!({})));
            feed(&mut n, &status(None, how.clone()));
        }
        let end = feed(&mut n, &success()).turn_end.map(|end| end.outcome);
        assert_eq!(end.as_deref(), Some("completed"), "{ended:?}");
    }
}

/// A Stop of `/compact` with a message waiting, in the order of the trial: the message is cancelled, the compaction
/// says it was aborted and the turn has a success result.
#[test]
fn a_stop_of_a_compaction_cancels_the_waiting_message_and_ends_the_turn_once() {
    let mut n = super::normalizer();
    n.begin_turn("turn-1");
    feed(&mut n, &status(Some("compacting"), json!({})));
    n.register_steer("turn-1", "steer-1");
    assert!(n.note_stop("turn-1", true));
    let dropped = feed(&mut n, &json!({"type": "command_lifecycle", "command_uuid": "steer-1", "state": "cancelled"}));
    assert!(dropped.turn_end.is_none(), "{dropped:?}");
    assert_eq!(dropped.steer.map(|report| report.taken), Some(None));
    let aborted = json!({"compact_result": "failed", "compact_error": "API Error: Request was aborted."});
    let closed = feed(&mut n, &status(None, aborted));
    assert_eq!(compaction_row(&closed), Some(("compact_failed".to_owned(), "Compaction stopped.".to_owned())));
    let seen = feed(&mut n, &json!({"type": "result", "subtype": "success", "is_error": false, "result": ""}));
    assert_eq!(seen.turn_end.map(|end| end.turn_id), Some("turn-1".to_owned()));
}

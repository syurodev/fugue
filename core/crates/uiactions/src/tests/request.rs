//! The life of a request the user is asked to start: who may move it and when.

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use fugue_platform::errcode::Code as ErrorCode;

use super::*;
use crate::{Effect, End, Outcome, RequestState, Running, Started, MAX_FINISHED, MAX_RUNNING, SESSION_LIMIT};

pub(super) fn ask(fixture: &Fixture, session: &str, title: &str) -> Result<String, Refusal> {
    let sent = draft(&[("title", text(title))]);
    run(fixture.service.request(session, "example.send", item("a", "1"), sent))
}

/// What the module's service sends when the user starts what was asked.
pub(super) fn as_asked(title: &str) -> Started<'static> {
    let draft = draft(&[("title", text(title))]);
    Started { action: "example.send", workspace: "w1", target: item("a", "1"), draft, user_filled: Vec::new() }
}

pub(super) fn start(fixture: &Fixture, id: &str, started: Started<'_>) -> Result<Running, ErrorCode> {
    run(fixture.service.start(id, started)).map_err(|error| error.code())
}

/// A read as the tool does one: the answer leaves, and what it told of an end is heard.
pub(super) fn state(fixture: &Fixture, id: &str) -> Option<RequestState> {
    let report = run(fixture.service.report("s1", id))?;
    if let Some(end) = report.heard {
        fixture.service.heard(end);
    }
    Some(report.state)
}

/// The owner says no, as the host tells it.
pub(super) fn ends(fixture: &Fixture, id: &str, end: End) {
    lock(&fixture.host.endings).insert(id.to_string(), Some(end));
    fixture.service.owner_ended(id, end);
}

pub(super) fn ready<F: Future<Output = ()>>(wait: std::pin::Pin<&mut F>) -> bool {
    wait.poll(&mut Context::from_waker(Waker::noop())) == Poll::Ready(())
}

pub(super) fn refused(outcome: Result<String, Refusal>) -> Code {
    match outcome {
        Err(Refusal::Rule { code, .. }) => code,
        other => panic!("not a refusal: {other:?}"),
    }
}

#[test]
fn uia_e20_only_the_claim_and_its_handle_move_a_request_on() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    assert_eq!(state(&f, &id), Some(RequestState::Waiting));
    assert_eq!(lock(&f.host.asks).as_slice(), [("Send", "Send New.".to_string(), Effect::Change)]);
    // The watching window got it once, with the draft and the action.
    let events = lock(&f.host.events);
    let action = events[0].action.as_ref().unwrap();
    assert_eq!((events.len(), events[0].request_id.as_str(), events[0].load), (1, id.as_str(), Load::OnClick));
    assert_eq!((action.id, action.label, action.effect), ("example.send", "Send", Effect::Change));
    assert!(action.tells.contains("sent, failed, state, reference") && !action.tells.contains("you changed"));
    assert!(action.tells_when_edited.contains("you changed"));
    // Both are true as they stand: the line of progress, and the name alone of the user's own field.
    for told in [&action.tells, &action.tells_when_edited] {
        assert!(told.contains("how far it got") && told.contains("the name, never the value"), "{told}");
    }
    drop(events);
    assert_eq!(f.service.asked(&id).unwrap().expires_at, super::start() + crate::REQUEST_TTL);

    let other_workspace = Started { workspace: "w2", ..as_asked("New") };
    let other_action = Started { action: "sample.run", ..as_asked("New") };
    for started in [other_workspace, other_action] {
        assert_eq!(start(&f, &id, started).err(), Some(ErrorCode::PermissionDenied));
    }
    assert_eq!(start(&f, "never-asked", as_asked("New")).err(), Some(ErrorCode::NotFound));
    assert_eq!(state(&f, &id), Some(RequestState::Waiting));

    let running = start(&f, &id, as_asked("New")).unwrap();
    // A second claim of a running one, and of a done one, is refused.
    assert_eq!(start(&f, &id, as_asked("New")).err(), Some(ErrorCode::FailedPrecondition));
    assert!(f.service.asked(&id).is_none());
    running.progress("3 of 10\n\u{202e}");
    let report = run(f.service.report("s1", &id)).unwrap();
    assert_eq!((report.state, report.body["progress"].as_str()), (RequestState::Running, Some("3 of 10")));
    assert!(!report.body.contains_key("outcome"));
    let done = running.finish(Outcome::ok().count("sent", 10).count("unheard_of", 1).field("state", "open").field("other", "x"));
    done.update("reference", "fixed, so not taken");
    let report = run(f.service.report("s1", &id)).unwrap();
    assert_eq!(report.state, RequestState::Done);
    let expected = serde_json::json!({"result": "ok", "counts": {"sent": 10}, "fields": {"state": "open"}});
    assert_eq!((&report.body["outcome"], &report.body["edited"]), (&expected, &serde_json::json!([])));
    assert!(!report.body.contains_key("progress"));
    done.update("state", "kept");
    assert_eq!(run(f.service.report("s1", &id)).unwrap().body["outcome"]["fields"]["state"], "kept");
    // Another session reads nothing of it, whatever the id.
    assert!(run(f.service.report("s2", &id)).is_none() && run(f.service.report("s1", "ask-9")).is_none());

    let steps: Vec<_> = lock(&f.host.steps).iter().map(|step| (step.action, step.stage, step.result)).collect();
    let send = "example.send";
    assert_eq!(steps, [(send, "made", "waiting"), (send, "started", "running"), (send, "ended", "ok")]);
}

#[test]
fn uia_e20_a_handle_that_goes_without_an_outcome_leaves_it_unknown() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    drop(start(&f, &id, as_asked("New")).unwrap());
    assert_eq!(state(&f, &id), Some(RequestState::OutcomeUnknown));
    assert_eq!(lock(&f.host.steps).last().unwrap().result, "outcome_unknown");
}

#[test]
fn uia_e20_of_claims_at_once_one_wins() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    // All are spawned before the first is joined, or they would claim one after the other.
    #[allow(clippy::needless_collect)]
    let running: Vec<_> = std::thread::scope(|scope| {
        let claims: Vec<_> = (0..8).map(|_| scope.spawn(|| start(&f, &id, as_asked("New")))).collect();
        claims.into_iter().filter_map(|claim| claim.join().unwrap().ok()).collect()
    });
    assert_eq!(running.len(), 1);
}

#[test]
fn uia_e20_a_request_that_ended_first_is_not_started() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    // The owner took the user's no; the record has not heard yet.
    lock(&f.host.endings).insert(id.clone(), Some(End::Declined));
    assert_eq!(start(&f, &id, as_asked("New")).err(), Some(ErrorCode::InteractionAlreadyAnswered));
    // A read asks the owner, so it never says waiting of an ended one.
    assert_eq!(state(&f, &id), Some(RequestState::Declined));
    assert_eq!(start(&f, &id, as_asked("New")).err(), Some(ErrorCode::FailedPrecondition));
}

#[test]
fn uia_e21_what_was_started_no_longer_ends_with_the_wait() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    let running = start(&f, &id, as_asked("New")).unwrap();
    for end in [End::Expired, End::Withdrawn, End::Declined] {
        f.service.owner_ended(&id, end);
    }
    assert_eq!(state(&f, &id), Some(RequestState::Running));
    running.finish(Outcome::ok());
    assert_eq!(state(&f, &id), Some(RequestState::Done));
}

#[test]
fn an_entry_that_ended_before_its_record_existed_is_ended_and_not_shown() {
    let f = fixture();
    let host = f.host.clone();
    *lock(&f.host.on_ask) = Some(Box::new(move || {
        lock(&host.endings).insert("ask-1".to_string(), Some(End::Withdrawn));
    }));
    let id = ask(&f, "s1", "New").unwrap();
    assert!(lock(&f.host.events).is_empty() && f.service.asked(&id).is_none());
    assert_eq!(lock(&f.host.steps).iter().map(|step| step.result).collect::<Vec<_>>(), ["withdrawn", "waiting"]);
}

#[test]
fn uia_e23_a_call_of_an_ended_run_makes_and_joins_no_request() {
    let f = fixture();
    let failed = |asked: Result<String, Refusal>| matches!(asked, Err(Refusal::Failed(_)));
    let runs = |run| {
        let host = f.host.clone();
        move || {
            lock(&host.runs).insert("s1".to_string(), run);
        }
    };
    // Ended before the call was served.
    runs(None)();
    assert!(failed(ask(&f, "s1", "New")) && lock(&f.host.asks).is_empty());

    // Ended and started again while the ask was checked: nothing is put before the user.
    runs(Some(2))();
    *lock(&f.host.during) = Some(Box::new(runs(Some(3))));
    assert!(failed(ask(&f, "s1", "New")) && lock(&f.host.asks).is_empty());

    // And while the owner took the request: the entry is taken back.
    *lock(&f.host.on_ask) = Some(Box::new(runs(Some(5))));
    assert!(failed(ask(&f, "s1", "New")));
    assert_eq!(lock(&f.host.retracted).as_slice(), ["s1"]);
    assert!(lock(&f.host.events).is_empty() && f.service.asked("ask-1").is_none());
    // The fake does not end it as the owner would.
    lock(&f.host.endings).insert("ask-1".to_string(), Some(End::Withdrawn));

    // The resumed run has the same ask open: the old call does not join it.
    let id = ask(&f, "s1", "New").unwrap();
    let (host, ended) = (f.host.clone(), runs(Some(4)));
    *lock(&f.host.on_run) = Some(Box::new(move || *lock(&host.on_run) = Some(Box::new(ended))));
    assert!(failed(ask(&f, "s1", "New")), "joined {id}");
}

#[test]
fn uia_e23_a_stop_during_the_checks_puts_nothing_before_the_user() {
    let f = fixture();
    let stop = || {
        let host = f.host.clone();
        move || *lock(&host.stopped) += 1
    };
    let failed = |asked: Result<String, Refusal>| matches!(asked, Err(Refusal::Failed(_)));
    *lock(&f.host.during) = Some(Box::new(stop()));
    assert!(failed(ask(&f, "s1", "New")) && lock(&f.host.asks).is_empty());
    // While the owner takes it: the entry is taken back.
    *lock(&f.host.on_ask) = Some(Box::new(stop()));
    assert!(failed(ask(&f, "s1", "New")));
    assert_eq!(lock(&f.host.retracted).as_slice(), ["s1"]);
    assert!(lock(&f.host.events).is_empty() && f.service.asked("ask-1").is_none());
    // The fake does not end it as the owner would.
    lock(&f.host.endings).insert("ask-1".to_string(), Some(End::Withdrawn));
    // A call made after the stop is a new one.
    assert!(ask(&f, "s1", "New").is_ok());
}

#[test]
fn uia_e23_the_end_of_a_session_drops_its_requests_and_what_runs_goes_on() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    let running = start(&f, &id, as_asked("New")).unwrap();
    let mut wait = pin!(f.service.wait(&id));
    f.service.end_session("s1");
    assert!(ready(wait.as_mut()) && state(&f, &id).is_none());
    running.progress("on");
    running.finish(Outcome::ok()).update("state", "kept");
    assert!(state(&f, &id).is_none());
    assert_eq!(lock(&f.host.steps).last().unwrap().stage, "ended");
}

#[test]
fn uia_e24_plan_mode_refuses_a_change_when_asked_and_when_started() {
    let f = fixture();
    *lock(&f.host.planning) = true;
    assert_eq!(refused(ask(&f, "s1", "New")), Code::PlanMode);
    assert!(lock(&f.host.asks).is_empty());
    let read = draft(&[("mode", text("alpha"))]);
    let id = run(f.service.request("s1", "example.send", item("a", "1"), read.clone())).unwrap();
    // The user turns the read into a change.
    let changed = Started { draft: draft(&[("mode", text("beta"))]), ..as_asked("New") };
    assert_eq!(start(&f, &id, changed).err(), Some(ErrorCode::PermissionDenied));
    assert_eq!(state(&f, &id), Some(RequestState::Waiting));
    assert!(start(&f, &id, Started { draft: read, ..as_asked("New") }).is_ok());

    // Plan is switched on while a change waits.
    *lock(&f.host.planning) = false;
    let id = ask(&f, "s2", "New").unwrap();
    *lock(&f.host.planning) = true;
    assert_eq!(start(&f, &id, as_asked("New")).err(), Some(ErrorCode::PermissionDenied));
    *lock(&f.host.planning) = false;
    assert!(start(&f, &id, as_asked("New")).is_ok());
}

#[test]
fn a_request_passes_the_checks_of_a_prefill() {
    let f = fixture();
    let request = |action: &str, target, sent| refused(run(f.service.request("s1", action, target, sent)));
    let title = |value: &str| draft(&[("title", text(value))]);
    assert_eq!(request("example.none", item("a", "1"), Draft::new()), Code::UnknownAction);
    assert_eq!(request("example.send", item("a", "9"), Draft::new()), Code::TargetNotVisible);
    assert_eq!(request("example.send", item("a", "1"), title("bad")), Code::InvalidValue);
    lock(&f.host.known).push("hidden-value".to_string());
    assert_eq!(request("example.send", item("a", "1"), title("hidden-value")), Code::SecretField);
    run(f.service.mute("s1", "example.editor", item("a", "2"))).unwrap();
    assert_eq!(request("example.send", item("a", "2"), Draft::new()), Code::DeclinedRecently);
    *lock(&f.host.mark) = None;
    assert_eq!(request("example.send", item("a", "1"), Draft::new()), Code::VaultLocked);
    assert!(lock(&f.host.asks).is_empty());
    for _ in 6..SESSION_LIMIT {
        request("example.none", item("a", "1"), Draft::new());
    }
    assert_eq!(request("example.none", item("a", "1"), Draft::new()), Code::RateLimited);
    let steps = lock(&f.host.steps);
    assert_eq!((steps[0].action, steps[0].stage, steps[0].result), ("", "made", "unknown_action"));
    assert_eq!((steps[1].action, steps[1].result), ("example.send", "target_not_visible"));
}

#[test]
fn a_session_runs_so_many_at_once_and_keeps_so_many_finished() {
    let f = fixture();
    let made = |title: usize| {
        f.clock.advance(Duration::from_secs(60));
        let id = ask(&f, "s1", &title.to_string()).unwrap();
        (start(&f, &id, as_asked(&title.to_string())), id)
    };
    let running: Vec<_> = (0..MAX_RUNNING).map(|title| made(title).0.unwrap()).collect();
    let (refused, id) = made(MAX_RUNNING);
    assert_eq!(refused.err(), Some(ErrorCode::FailedPrecondition));
    assert_eq!(state(&f, &id), Some(RequestState::Waiting));
    drop(running);
    // The owner's end finishes one too.
    ends(&f, &id, End::Withdrawn);

    let first = "ask-1";
    for title in 10..10 + MAX_FINISHED - MAX_RUNNING - 1 {
        drop(made(title).0.unwrap());
    }
    assert!(state(&f, first).is_some());
    drop(made(99).0.unwrap());
    assert!(state(&f, first).is_none(), "the oldest of the finished goes first");
    assert!(state(&f, "ask-2").is_some());
}

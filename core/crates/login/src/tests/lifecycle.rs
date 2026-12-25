use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_platform::ids::Sequence;

use super::{refused, Fake, Harness, APP, SESSION};
use crate::{Config, LoginService, LoginState, LoginVendor, Progress};

#[tokio::test(start_paused = true)]
async fn the_prompt_is_relayed_and_an_exit_is_success_only_when_the_status_says_so() {
    for (logged_in, code, outcome) in [
        (true, Some(0), LoginState::Succeeded),
        (false, Some(0), LoginState::Failed),
        (true, Some(1), LoginState::Failed),
        (true, None, LoginState::Failed),
    ] {
        let mut h = Harness::new();
        h.vendor.logged_in.store(logged_in, Ordering::SeqCst);
        let id = h.start().await;
        assert_eq!(h.snapshot(), format!(r#"{{"logins":[{{"vendor":"claude","login_id":"{id}","state":"started"}}]}}"#));
        let child = h.vendor.child();
        child.say("visit https://example.invalid");
        assert_eq!(h.reach(LoginState::Waiting).await.prompt, "visit https://example.invalid");
        assert!(h.snapshot().contains(r#""state":"waiting","prompt":"visit https://example.invalid""#));
        // The lines still queued at the exit are relayed before the outcome.
        child.say("done");
        child.end(code);
        assert_eq!(h.reach(LoginState::Waiting).await.prompt, "visit https://example.invalid\ndone");
        h.reach(outcome).await;
        assert_eq!(h.snapshot(), r#"{"logins":[]}"#);
        // The slot is free by the time the outcome is out.
        h.start().await;
    }
}

#[tokio::test(start_paused = true)]
async fn the_prompt_is_bounded_and_a_dropped_line_publishes_nothing() {
    let mut h = Harness::new();
    h.start().await;
    let child = h.vendor.child();
    child.say(&"a".repeat(4000));
    h.reach(LoginState::Waiting).await;
    child.say(&"b".repeat(96));
    child.say(&"c".repeat(95));
    let prompt = h.reach(LoginState::Waiting).await.prompt;
    assert_eq!(prompt.len(), 4096);
    assert!(!prompt.contains('b'));
    h.no_event();
}

#[tokio::test(start_paused = true)]
async fn one_login_per_vendor_until_it_is_cancelled() {
    let mut h = Harness::new();
    let id = h.start().await;
    let again = refused(h.service.start(APP, "claude").await);
    assert_eq!(again, (Code::AlreadyExists, format!("a login is already running for claude (login {id})")));
    h.service.cancel(APP, "claude").await.unwrap();
    assert_eq!(h.vendor.child().stops.load(Ordering::SeqCst), 1);
    h.reach(LoginState::Cancelled).await;
    assert_eq!(refused(h.service.cancel(APP, "claude").await), (Code::NotFound, "no login is running for claude".to_owned()));
    h.start().await;
}

#[tokio::test(start_paused = true)]
async fn a_login_times_out_after_fifteen_minutes_and_is_stopped() {
    for (terminal, outcome) in [(false, LoginState::TimedOut), (true, LoginState::NeedsTerminal)] {
        let mut h = Harness::new();
        h.vendor.terminal.store(terminal, Ordering::SeqCst);
        h.start().await;
        tokio::time::sleep(Duration::from_secs(15 * 60 - 1)).await;
        h.no_event();
        h.reach(outcome).await;
        assert_eq!(h.vendor.child().stops.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn what_start_refuses_leaves_no_slot() {
    let mut h = Harness::new();
    let denied = (Code::PermissionDenied, "only local principals may use accounts".to_owned());
    assert_eq!(refused(h.service.start(SESSION, "claude").await), denied);
    assert_eq!(refused(h.service.cancel(SESSION, "claude").await), denied);
    assert_eq!(refused(h.service.start(APP, "nope").await).0, Code::VendorUnsupported);
    assert_eq!(
        refused(h.service.start(APP, "other").await),
        (Code::FailedPrecondition, "other has no login command; sign in from the other app".to_owned())
    );
    h.vendor.refuses_to_start.store(true, Ordering::SeqCst);
    assert_eq!(refused(h.service.start(APP, "claude").await), (Code::NotFound, "start the claude login".to_owned()));
    h.no_event();
    h.vendor.refuses_to_start.store(false, Ordering::SeqCst);
    h.start().await;
}

#[tokio::test(start_paused = true)]
async fn closing_stops_the_process_without_a_final_event() {
    let mut h = Harness::new();
    h.start().await;
    h.service.close().await;
    assert_eq!(h.vendor.child().stops.load(Ordering::SeqCst), 1);
    assert!(h.vendor.child().killed.load(Ordering::SeqCst), "the shutdown left the graceful steps");
    h.no_event();
    assert_eq!(refused(h.service.start(APP, "claude").await).0, Code::Unavailable);
}

#[tokio::test(start_paused = true)]
async fn a_caller_that_goes_away_before_the_answer_stops_its_login() {
    let mut h = Harness::new();
    let mut start = Box::pin(h.service.start(APP, "claude"));
    tokio::select! {
        biased;
        _ = &mut start => {}
        () = std::future::ready(()) => {}
    }
    drop(start);
    h.reach(LoginState::Started).await;
    h.reach(LoginState::Cancelled).await;
    assert_eq!(h.vendor.child().stops.load(Ordering::SeqCst), 1);
    assert_eq!(h.snapshot(), r#"{"logins":[]}"#);
    h.start().await;
}

/// Closing ends a start and a status check, and waits for what they do about it.
#[tokio::test(start_paused = true)]
async fn closing_waits_for_the_start_and_the_status_check_under_way() {
    let h = Harness::new();
    h.vendor.slow_start.store(true, Ordering::SeqCst);
    let service = Arc::clone(&h.service);
    let start = tokio::spawn(async move { service.start(APP, "claude").await });
    tokio::time::sleep(Duration::from_millis(1)).await;
    h.service.close().await;
    assert_eq!(h.vendor.ended.load(Ordering::SeqCst), 1);
    assert_eq!(refused(start.await.unwrap()).0, Code::Unavailable);

    let mut h = Harness::new();
    h.vendor.slow_status.store(true, Ordering::SeqCst);
    h.start().await;
    h.vendor.child().end(Some(0));
    tokio::time::sleep(Duration::from_millis(1)).await;
    h.service.close().await;
    assert_eq!(h.vendor.ended.load(Ordering::SeqCst), 1);
    h.no_event();
}

/// A cancel during the start ends the start: nothing of it goes on, and only its end is shown.
#[tokio::test(start_paused = true)]
async fn a_cancel_during_the_start_ends_the_start() {
    let mut h = Harness::new();
    h.vendor.slow_start.store(true, Ordering::SeqCst);
    let service = Arc::clone(&h.service);
    let start = tokio::spawn(async move { service.start(APP, "claude").await });
    tokio::time::sleep(Duration::from_millis(1)).await;
    assert_eq!(h.snapshot(), r#"{"logins":[]}"#);
    h.service.cancel(APP, "claude").await.unwrap();
    assert_eq!(h.vendor.ended.load(Ordering::SeqCst), 1);
    let id = start.await.unwrap().unwrap();
    assert_eq!(h.reach(LoginState::Cancelled).await.login_id, id);
    h.no_event();
}

/// The outcome of one login reaches the clients before anything of the next: they replace a login
/// by its vendor.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_next_login_is_not_announced_before_the_outcome_of_the_last() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (entered, at_the_outcome) = mpsc::channel();
    let (release, gate) = mpsc::channel::<()>();
    let (next, announced) = mpsc::channel();
    let (published, gate) = (Arc::clone(&seen), Mutex::new(Some(gate)));
    let publish = move |progress: &Progress| {
        if progress.state == LoginState::Cancelled {
            if let Some(gate) = gate.lock().unwrap().take() {
                entered.send(()).unwrap();
                gate.recv_timeout(Duration::from_secs(30)).unwrap();
            }
        }
        if progress.state == LoginState::Started {
            let _ = next.send(());
        }
        published.lock().unwrap().push((progress.login_id.clone(), progress.state));
    };
    let vendors = [("claude".to_owned(), Some(Arc::new(Fake::default()) as Arc<dyn LoginVendor>))];
    let ids = Arc::new(Sequence::new("login"));
    let service = LoginService::new(Config::default(), vendors.into_iter().collect(), ids, Box::new(publish), Box::new(|_| {}));
    let service = Arc::new(service);

    let first = service.start(APP, "claude").await.unwrap();
    announced.recv().unwrap();
    let cancelled = Arc::clone(&service);
    let cancel = tokio::spawn(async move { cancelled.cancel(APP, "claude").await });
    at_the_outcome.recv_timeout(Duration::from_secs(30)).unwrap();
    let started = Arc::clone(&service);
    let second = tokio::spawn(async move { started.start(APP, "claude").await });
    // Nothing says that a publisher waits, so it is given a moment to be wrong in: too short a
    // moment can only let a broken service pass, never fail a right one.
    let early = announced.recv_timeout(Duration::from_millis(200));
    release.send(()).unwrap();
    assert!(early.is_err(), "the next login was announced over the outcome under way");
    cancel.await.unwrap().unwrap();
    let second = second.await.unwrap().unwrap();
    announced.recv_timeout(Duration::from_secs(30)).unwrap();
    let seen = seen.lock().unwrap().clone();
    let at = |id: &str, state| seen.iter().position(|one| *one == (id.to_owned(), state)).unwrap();
    assert!(at(&first, LoginState::Cancelled) < at(&second, LoginState::Started));
}

use std::sync::atomic::Ordering;
use std::time::Duration;

use fugue_platform::errcode::Code;

use super::{refused, Harness, APP, SESSION};
use crate::LoginState;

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

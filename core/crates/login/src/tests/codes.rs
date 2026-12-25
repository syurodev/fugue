use std::sync::atomic::Ordering;

use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;

use super::{refused, Harness, APP, SESSION, TUI};
use crate::LoginState;

fn pasted(text: &str) -> Secret<String> {
    Secret::new(text.to_owned())
}

#[tokio::test(start_paused = true)]
async fn a_code_is_written_once_per_command_and_never_shown() {
    let mut h = Harness::new();
    let id = h.start().await;
    for _ in 0..2 {
        h.service.submit_code(APP, "c1", &id, pasted("abc#def")).await.unwrap();
    }
    assert_eq!(*h.vendor.child().written.lock().unwrap(), ["abc#def"]);
    assert!(!h.snapshot().contains("abc#def"));
    h.no_event();
    let other_login = h.service.submit_code(APP, "c1", "login-9", pasted("x")).await;
    assert_eq!(refused(other_login).1, "command_id was previously used with a different login_id");
    assert_eq!(refused(h.service.submit_code(TUI, "c1", &id, pasted("x")).await).0, Code::PermissionDenied);
    let not_owner = h.service.submit_code(TUI, "c2", &id, pasted("x")).await;
    assert_eq!(refused(not_owner), (Code::PermissionDenied, "login belongs to another principal".to_owned()));
}

#[tokio::test(start_paused = true)]
async fn what_submit_refuses_writes_nothing() {
    let mut h = Harness::new();
    let id = h.start().await;
    let long = "a".repeat(1025);
    for (command, login, code) in
        [("", id.as_str(), "x"), ("c", "", "x"), ("c", &id, ""), ("c", &id, &long), ("c", &id, "a\nb"), ("c", &id, "é")]
    {
        let result = h.service.submit_code(APP, command, login, pasted(code)).await;
        assert_eq!(refused(result).0, Code::InvalidArgument, "{command:?} {login:?} {}", code.len());
    }
    assert_eq!(refused(h.service.submit_code(SESSION, "c", &id, pasted("x")).await).0, Code::PermissionDenied);
    let unknown = h.service.submit_code(APP, "c3", "login-9", pasted("x")).await;
    assert_eq!(refused(unknown), (Code::FailedPrecondition, "login is not running".to_owned()));
    let child = h.vendor.child();
    assert!(child.written.lock().unwrap().is_empty());

    child.closed_stdin.store(true, Ordering::SeqCst);
    let closed = (Code::FailedPrecondition, "login process is no longer accepting input".to_owned());
    assert_eq!(refused(h.service.submit_code(APP, "c4", &id, pasted("x")).await), closed);
    // A repeat answers as the first did.
    child.closed_stdin.store(false, Ordering::SeqCst);
    assert_eq!(refused(h.service.submit_code(APP, "c4", &id, pasted("x")).await), closed);
    child.end(Some(1));
    h.reach(LoginState::Failed).await;
    assert_eq!(refused(h.service.submit_code(APP, "c5", &id, pasted("x")).await).1, "login is not running");
}

#[tokio::test(start_paused = true)]
async fn a_vendor_that_takes_no_code_is_told_so() {
    let mut h = Harness::new();
    h.vendor.no_code.store(true, Ordering::SeqCst);
    let id = h.start().await;
    let result = h.service.submit_code(APP, "c", &id, pasted("x")).await;
    assert_eq!(refused(result), (Code::FailedPrecondition, "vendor login does not accept a pasted code".to_owned()));
}

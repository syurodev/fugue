//! What the check of an extra account records and asks again, and what is taken from a session
//! that runs on a key.

use std::sync::atomic::Ordering;

use fugue_vendor_contract::{CheckOutcome, Init, LoginState, Observation};

use super::accounts::{configured, no_target, resume, started_homes, EXTRA};
use super::session_tools::{spec, Served, PID};
use super::*;

fn checked(host: &Host) -> (bool, CheckOutcome, LoginState) {
    let account = host.accounts.account("claude", EXTRA).unwrap();
    (account.check_failed, account.check_outcome, account.login)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_status_command_that_errs_is_a_failed_check_that_keeps_the_login() {
    let host = configured(&[("s-work", EXTRA)]).await;
    resume(&host, "resume-1", "s-work").await.unwrap();
    assert!(host.service.close_command("close-1", "s-work").await.unwrap());
    assert_eq!(checked(&host), (false, CheckOutcome::Ok, LoginState::LoggedIn));
    host.vendor.probe_fails.store(true, Ordering::SeqCst);
    let refused = resume(&host, "resume-2", "s-work").await.unwrap_err();
    assert_eq!(refused.message(), failure::ACCOUNT_UNCHECKED);
    assert_eq!(checked(&host), (true, CheckOutcome::Failed, LoginState::LoggedIn));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_removed_while_its_cli_is_asked_starts_nothing() {
    for disabled in [false, true] {
        let host = configured(&[("s-work", EXTRA)]).await;
        host.vendor.login_gate.hold();
        let service = Arc::clone(&host.service);
        let resuming = tokio::spawn(async move { service.resume_command("resume-1", "s-work", no_target()).await });
        host.vendor.login_gate.entered.notified().await;
        {
            let mut configured = host.vendor.configured.lock().unwrap();
            if disabled {
                configured.0 = false;
            } else {
                configured.1.clear();
            }
        }
        host.vendor.login_gate.release();
        let refused = resuming.await.unwrap().unwrap_err();
        assert_eq!(refused.message(), failure::ACCOUNT_NOT_CONFIGURED, "disabled={disabled}");
        assert!(started_homes(&host).is_empty());
        host.stop().await;
    }
}

/// The end of the turn waits for its snapshot; the session's token is gone before that.
#[tokio::test(flavor = "multi_thread")]
async fn the_token_of_a_session_on_a_key_goes_before_its_turn_is_ended() {
    let host = configured(&[("s-work", EXTRA)]).await;
    *host.vendor.pid.lock().unwrap() = PID;
    *host.snapshots.baseline.lock().unwrap() = Some("base".to_owned());
    resume(&host, "resume-1", "s-work").await.unwrap();
    let token = spec(&host).session_token;
    let served = Served::over(&host);
    served.attach(1, &token, Some(PID)).await.unwrap();
    host.send("send-1", "s-work", "hello").await.unwrap();
    host.snapshots.end_gate.hold();
    host.vendor.emit(Observation { init: Some(Init { on_key: true, ..Init::default() }), ..Observation::default() });
    host.snapshots.end_gate.entered.notified().await;
    assert!(served.attach(2, &token, Some(PID)).await.is_err(), "the token still attaches");
    assert!(served.tools.list_tools(served.connection(1, Some(PID))).is_err(), "the attached connection still asks");
    host.snapshots.end_gate.release();
    host.until("s-work", |event| event.kind == "VendorSessionClosed").await;
    host.stop().await;
}

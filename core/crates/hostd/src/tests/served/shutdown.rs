//! A host that ends while the vendor CLI runs: `testdata/fake-claude.sh` here ignores `SIGINT`
//! and `SIGTERM`, the services are closed with the deadline of `main` and the runtime is ended as
//! `main` ends it. No process may outlive either.

use std::fs;
use std::future::Future;

use fugue_proto::generated::fugue::accounts::v1 as pb;
use fugue_proto::generated::fugue::vendors::v1::Vendor;

use super::accounts_rpc::{alive, cancel_request, code_request, login_events, pid_in, pipe, reach, start_request};
use super::{Host, Setup};
use crate::CLOSE_DEADLINE;

/// Runs `drive` up to the point where a CLI runs, then ends the host and checks that the CLI is
/// gone. `drive` answers the file that holds the CLI's process id.
fn no_process_outlives_the_host<F>(drive: impl FnOnce(Host) -> F)
where
    F: Future<Output = (Host, &'static str)>,
{
    let runtime = crate::build_runtime().unwrap();
    let pid = crate::run_to_exit(runtime, async {
        let host = Host::start(Setup::default()).await;
        fs::write(host.path("home/stubborn"), "").unwrap();
        let (mut host, file) = drive(host).await;
        let pid = pid_in(&host, file).await;
        assert!(alive(&pid));
        host.drain().await;
        host.core.accounts.close(CLOSE_DEADLINE).await.unwrap();
        assert!(!alive(&pid), "the close left the CLI running");
        host.stop().await;
        pid
    });
    assert!(!alive(&pid));
}

#[test]
fn a_running_login_is_killed() {
    no_process_outlives_the_host(|host| async move {
        let app = host.app().await;
        let mut events = login_events(&host).await;
        app.start_login(start_request(Vendor::VENDOR_CLAUDE)).await.unwrap();
        reach(&mut events, "waiting").await;
        (host, "home/login.pid")
    });
}

/// The user cancelled, the CLI ignores it, and the host stops during the graceful steps.
#[test]
fn a_login_being_cancelled_is_killed() {
    no_process_outlives_the_host(|host| async move {
        let app = host.app().await;
        let mut events = login_events(&host).await;
        app.start_login(start_request(Vendor::VENDOR_CLAUDE)).await.unwrap();
        reach(&mut events, "waiting").await;
        let cancel = tokio::spawn(async move { app.cancel_login(cancel_request(Vendor::VENDOR_CLAUDE)).await });
        // It cannot end before the graceful steps have.
        tokio::task::yield_now().await;
        assert!(!cancel.is_finished());
        (host, "home/login.pid")
    });
}

#[test]
fn a_hung_account_check_is_killed() {
    no_process_outlives_the_host(|host| async move {
        pipe(&host, "home/status-gate");
        let app = host.app().await;
        tokio::spawn(async move { app.check_accounts(pb::CheckAccountsRequest::default()).await });
        (host, "home/status.pid")
    });
}

#[test]
fn a_login_still_looking_at_the_cli_is_killed() {
    no_process_outlives_the_host(|host| async move {
        pipe(&host, "home/status-gate");
        let app = host.app().await;
        tokio::spawn(async move { app.start_login(start_request(Vendor::VENDOR_CLAUDE)).await });
        (host, "home/status.pid")
    });
}

#[test]
fn a_hung_status_check_after_a_login_is_killed() {
    no_process_outlives_the_host(|host| async move {
        let app = host.app().await;
        let mut events = login_events(&host).await;
        let login_id = app.start_login(start_request(Vendor::VENDOR_CLAUDE)).await.unwrap().login_id;
        reach(&mut events, "waiting").await;
        // What the start of the login ran has written the file already.
        fs::remove_file(host.path("home/status.pid")).unwrap();
        pipe(&host, "home/status-gate");
        app.submit_code(code_request("c1", &login_id, "good-code")).await.unwrap();
        (host, "home/status.pid")
    });
}

/// What a forced exit runs: no close, and no runtime to wait with.
#[test]
fn a_forced_exit_kills_the_running_login() {
    let runtime = crate::build_runtime().unwrap();
    crate::run_to_exit(runtime, async {
        let host = Host::start(Setup::default()).await;
        fs::write(host.path("home/stubborn"), "").unwrap();
        let app = host.app().await;
        app.start_login(start_request(Vendor::VENDOR_CLAUDE)).await.unwrap();
        let pid = pid_in(&host, "home/login.pid").await;
        host.core.state.before_forced_exit();
        super::until("the death of the login", || !alive(&pid)).await;
        host.stop().await;
    });
}

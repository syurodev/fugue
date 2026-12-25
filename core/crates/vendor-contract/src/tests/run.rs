//! The command runner against shell scripts; no vendor is ever started.

use std::ffi::OsString;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;
use fugue_process::{Env, ProcessHost};
use tokio_util::sync::CancellationToken;

use crate::*;

/// Far more than any script needs: reaching it is a failure, not a measurement.
const PATIENCE: Duration = Duration::from_secs(60);

fn host() -> ProcessHost {
    ProcessHost::new(std::env::var_os("PATH").unwrap_or_default(), |_| {})
}

fn script(body: &str) -> Command {
    let env: Env = [("PATH", std::env::var_os("PATH").unwrap_or_default())].into_iter().collect();
    Command {
        name: "claude",
        path: "/bin/sh".into(),
        args: ["-c", body].map(OsString::from).to_vec(),
        env,
        process_id: "test".into(),
        ..Command::default()
    }
}

#[tokio::test]
async fn a_command_reports_its_output_and_exit_and_a_cut_one_did_not_run() {
    let (host, cancel) = (host(), CancellationToken::new());
    let result = run_command(&host, &script("echo hi; exit 3"), 1024, PATIENCE, &cancel).await.unwrap();
    assert_eq!((result.stdout.as_str(), result.exit_code, result.ran), ("hi\n", 3, true));
    let flood = run_command(&host, &script("while :; do echo aaaaaaaaaaaaaaaa; done"), 256, PATIENCE, &cancel).await.unwrap();
    assert!(!flood.ran && flood.stdout.is_empty());
}

#[tokio::test]
async fn a_slow_or_canceled_command_is_a_typed_error() {
    let (host, cancel) = (host(), CancellationToken::new());
    let slow = script("exec sleep 1000");
    let error = run_command(&host, &slow, 64, Duration::ZERO, &cancel).await.err().unwrap();
    assert_eq!(error.code(), Code::DeadlineExceeded);
    cancel.cancel();
    assert_eq!(run_command(&host, &slow, 64, PATIENCE, &cancel).await.err().unwrap().code(), Code::Canceled);
    assert!(probe_login(&host, &slow, |_| LoginState::LoggedIn, &cancel).await.is_err());
}

#[tokio::test]
async fn a_login_relays_lines_and_takes_the_code_on_stdin() {
    let host = host();
    let mut login = start_login(&host, &script("echo open-this; read code; echo \"got $code\" >&2")).await.unwrap();
    assert_eq!(login.next_line().await.unwrap().reveal(), "open-this");
    login.write_code(&Secret::new("abc".to_owned())).await.unwrap();
    assert_eq!(login.next_line().await.unwrap().reveal(), "got abc");
    assert!(login.next_line().await.is_none());
    assert_eq!(login.wait().await, Some(0));
    login.stop(&CancellationToken::new()).await.unwrap();
}

#[tokio::test]
async fn taken_lines_are_read_while_the_run_is_waited_for_and_stopped() {
    let host = host();
    let mut login = start_login(&host, &script("echo ready; exec sleep 1000")).await.unwrap();
    let mut lines = login.take_lines().unwrap();
    assert!(login.take_lines().is_none() && login.next_line().await.is_none());
    let read = async {
        assert_eq!(lines.recv().await.unwrap().reveal(), "ready");
        login.stop(&CancellationToken::new()).await.unwrap();
        assert!(lines.recv().await.is_none());
    };
    tokio::join!(read, login.wait());
}

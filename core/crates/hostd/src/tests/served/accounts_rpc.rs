//! The vendor accounts as a client reaches them, over the fake CLI.

#![allow(clippy::disallowed_methods)]

use std::fs;
use std::process::{Command, Stdio};

use fugue_proto::generated::fugue::accounts::v1 as pb;
use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_proto::generated::fugue::vendors::v1::Vendor;
use fugue_rpc::{encode_message, CallError};
use serde_json::json;

use super::{until, Client, Host, Setup, DEADLINE};
use crate::events::{Event, Subscription};

const CODE: &str = "canary-code-8b12";

pub(super) fn start_request(vendor: Vendor) -> pb::StartLoginRequest {
    pb::StartLoginRequest { vendor: vendor.into(), ..Default::default() }
}

pub(super) fn cancel_request(vendor: Vendor) -> pb::CancelLoginRequest {
    pb::CancelLoginRequest { vendor: vendor.into(), ..Default::default() }
}

pub(super) fn code_request(command: &str, login_id: &str, code: &str) -> pb::SubmitLoginCodeRequest {
    pb::SubmitLoginCodeRequest {
        command_id: command.to_owned(),
        login_id: login_id.to_owned(),
        code: code.to_owned(),
        ..Default::default()
    }
}

fn refusal<T>(result: Result<T, CallError>) -> (&'static str, String) {
    let Err(error) = result else { panic!("the call was accepted") };
    (error.code, error.host_message.unwrap_or_default())
}

async fn account(client: &Client) -> pb::Account {
    let mut listed = client.list_accounts(pb::ListAccountsRequest::default()).await.unwrap();
    assert_eq!(listed.accounts.len(), 1);
    listed.accounts.remove(0)
}

async fn next(events: &mut Subscription) -> Event {
    tokio::time::timeout(DEADLINE, events.next()).await.unwrap().unwrap()
}

fn text(event: &Event) -> String {
    String::from_utf8(event.payload.to_vec()).unwrap()
}

pub(super) async fn login_events(host: &Host) -> Subscription {
    let mut events = host.core.hub.subscribe("login", None).await.unwrap();
    events.take_snapshot().unwrap();
    events
}

/// The events until the login in `state`, as one text.
pub(super) async fn reach(events: &mut Subscription, state: &str) -> String {
    let mut seen = String::new();
    loop {
        let payload = text(&next(events).await);
        seen.push_str(&payload);
        if payload.contains(&format!(r#""state":"{state}""#)) {
            return seen;
        }
    }
}

/// Whether a process of this test's host still exists; a reaped one does not.
pub(super) fn alive(pid: &str) -> bool {
    Command::new("kill").args(["-0", pid]).stderr(Stdio::null()).status().unwrap().success()
}

/// The process of a fake command, once it has written its id down.
pub(super) async fn pid_in(host: &Host, file: &str) -> String {
    let file = host.path(file);
    until("the fake command", || fs::read_to_string(&file).is_ok_and(|pid| pid.ends_with('\n'))).await;
    let pid = fs::read_to_string(&file).unwrap().trim().to_owned();
    assert!(alive(&pid));
    pid
}

pub(super) fn pipe(host: &Host, name: &str) {
    assert!(Command::new("mkfifo").arg(host.path(name)).status().unwrap().success());
}

#[tokio::test]
async fn a_login_is_followed_on_the_topic_and_its_code_stays_secret() {
    let host = Host::start(Setup::default()).await;
    let app = host.app().await;
    let mut quota = host.core.hub.subscribe("quota", None).await.unwrap();
    let mut seen = String::from_utf8(quota.take_snapshot().unwrap().0).unwrap();
    let mut events = login_events(&host).await;
    assert_eq!(account(&app).await.state, "unknown");

    let checked = app.check_accounts(pb::CheckAccountsRequest::default()).await.unwrap();
    assert_eq!(checked.checks[0].outcome, "ok");
    assert_eq!((checked.accounts[0].login.as_str(), checked.accounts[0].state.as_str()), ("logged_out", "needs_login"));

    let login_id = app.start_login(start_request(Vendor::VENDOR_CLAUDE)).await.unwrap().login_id;
    let prompt = reach(&mut events, "waiting").await;
    assert!(prompt.contains(r"https://example.test/oauth?a=1\u0026b=2"), "{prompt}");
    seen.push_str(&prompt);

    // Refusals first, each carrying the code.
    let other = host.client(hostpb::ClientKind::CLIENT_KIND_CLI).await;
    let long = CODE.repeat(100);
    for refused in [
        other.submit_code(code_request("c1", &login_id, CODE)).await,
        app.submit_code(code_request("c2", "nobody", CODE)).await,
        app.submit_code(code_request("", &login_id, CODE)).await,
        app.submit_code(code_request("c3", &login_id, &format!("{CODE}\n"))).await,
        app.submit_code(code_request("c4", &login_id, &long)).await,
    ] {
        seen.push_str(&format!("{:?}", refused.unwrap_err()));
    }
    let wrong = app.submit_code(code_request("c5", &login_id, CODE)).await.unwrap();
    seen.push_str(&String::from_utf8_lossy(&encode_message(&wrong)));
    seen.push_str(&reach(&mut events, "waiting").await);
    app.submit_code(code_request("c6", &login_id, "good-code")).await.unwrap();
    seen.push_str(&reach(&mut events, "succeeded").await);

    let logged_in = account(&app).await;
    assert_eq!((logged_in.login.as_str(), logged_in.state.as_str(), logged_in.cli.as_str()), ("logged_in", "ok", "installed"));
    assert_eq!(refusal(app.submit_code(code_request("c7", &login_id, CODE)).await).1, "login is not running");
    // Latest for its key: one not yet taken is replaced, so the last state is what arrives.
    let changed = text(&next(&mut quota).await);
    assert!(changed.contains(r#""login":"logged_in""#), "{changed}");
    seen.push_str(&changed);
    seen.push_str(&String::from_utf8_lossy(&encode_message(&logged_in)));
    seen.push_str(&host.log());
    assert!(!seen.contains("canary"), "{seen}");
    // The status command prints an email address; the host keeps one boolean of it.
    assert!(!seen.contains("example.com"), "{seen}");
    host.stop().await;
}

/// A login is the vendor CLI's own and needs no vault.
#[tokio::test]
async fn a_vault_that_locks_during_a_login_leaves_the_login_to_end() {
    let host = Host::start(Setup { keyring: true, ..Default::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let mut events = login_events(&host).await;
    let login_id = app.start_login(start_request(Vendor::VENDOR_CLAUDE)).await.unwrap().login_id;
    reach(&mut events, "waiting").await;
    host.core.vault.lock();
    app.submit_code(code_request("c1", &login_id, "good-code")).await.unwrap();
    reach(&mut events, "succeeded").await;
    assert_eq!(account(&app).await.login, "logged_in");
    assert_eq!(app.list_secrets(Default::default()).await.unwrap().secrets.len(), 0);
    host.stop().await;
}

#[tokio::test]
async fn a_cancelled_login_and_a_stopping_host_leave_no_process() {
    let host = Host::start(Setup::default()).await;
    let app = host.app().await;
    let mut events = login_events(&host).await;

    app.start_login(start_request(Vendor::VENDOR_CLAUDE)).await.unwrap();
    let pid = pid_in(&host, "home/login.pid").await;
    assert_eq!(refusal(app.start_login(start_request(Vendor::VENDOR_CLAUDE)).await).0, "already_exists");
    app.cancel_login(cancel_request(Vendor::VENDOR_CLAUDE)).await.unwrap();
    reach(&mut events, "cancelled").await;
    until("the end of the cancelled process", || !alive(&pid)).await;
    assert_eq!(refusal(app.cancel_login(cancel_request(Vendor::VENDOR_CLAUDE)).await).0, "not_found");
    assert_ne!(account(&app).await.login, "logged_in");

    fs::remove_file(host.path("home/login.pid")).unwrap();
    app.start_login(start_request(Vendor::VENDOR_CLAUDE)).await.unwrap();
    let pid = pid_in(&host, "home/login.pid").await;
    host.core.accounts.close(DEADLINE).await.unwrap();
    assert!(!alive(&pid), "the host left the login running");
    host.stop().await;
}

/// The caller leaves while the CLI is still being looked at, before it was told of the login.
#[tokio::test]
async fn a_login_whose_caller_leaves_before_the_answer_is_stopped() {
    let host = Host::start(Setup::default()).await;
    let mut events = login_events(&host).await;
    pipe(&host, "home/status-gate");

    let leaving = host.app().await;
    let call = tokio::spawn(async move { leaving.start_login(start_request(Vendor::VENDOR_CLAUDE)).await });
    let runs = host.path("home/status-runs");
    until("the status command", || runs.exists()).await;
    let looking = pid_in(&host, "home/status.pid").await;
    call.abort();
    assert!(call.await.unwrap_err().is_cancelled());
    // Nothing lets the status command go: the start that nobody waits for kills it.
    reach(&mut events, "cancelled").await;
    assert!(!alive(&looking), "the look at the CLI went on");
    assert!(!host.path("home/login.pid").exists(), "the abandoned login was started");
    assert_eq!(String::from_utf8(events_snapshot(&host).await).unwrap(), r#"{"logins":[]}"#);
    host.stop().await;
}

async fn events_snapshot(host: &Host) -> Vec<u8> {
    host.core.hub.subscribe("login", None).await.unwrap().take_snapshot().unwrap().0
}

#[tokio::test]
async fn a_missing_cli_and_an_unknown_vendor_are_refused_as_such() {
    let host = Host::start(Setup { no_cli: true, ..Default::default() }).await;
    let app = host.app().await;
    let checked = app.check_accounts(pb::CheckAccountsRequest::default()).await.unwrap();
    assert_eq!(checked.checks[0].outcome, "not_installed");
    assert_eq!(checked.accounts[0].cli, "not_installed");
    assert_eq!(refusal(app.start_login(start_request(Vendor::VENDOR_CLAUDE)).await).0, "not_found");
    let other = pb::CheckAccountsRequest { vendors: vec![Vendor::VENDOR_CODEX.into()], ..Default::default() };
    assert_eq!(refusal(app.check_accounts(other).await).0, "invalid_argument");
    assert_eq!(refusal(app.start_login(start_request(Vendor::VENDOR_CODEX)).await).1, "the vendor is not supported yet");

    let stranger = host.connect().await;
    let refused = [
        refusal(stranger.list_accounts(pb::ListAccountsRequest::default()).await).0,
        refusal(stranger.check_accounts(pb::CheckAccountsRequest::default()).await).0,
        refusal(stranger.start_login(start_request(Vendor::VENDOR_CLAUDE)).await).0,
        refusal(stranger.cancel_login(cancel_request(Vendor::VENDOR_CLAUDE)).await).0,
        refusal(stranger.submit_code(code_request("c", "l", CODE)).await).0,
    ];
    assert_eq!(refused, ["permission_denied"; 5]);
    host.stop().await;
}

/// The account as the quota topic has it before and after a check, and the two events a login
/// opens with.
#[tokio::test(flavor = "multi_thread")]
async fn a_login_is_told_as_started_and_then_as_waiting_for_the_code() {
    let host = Host::start(Setup::default()).await;
    let app = host.app().await;
    let json = |bytes: &str| serde_json::from_str::<serde_json::Value>(bytes).unwrap();
    let mut quota = host.core.hub.subscribe("quota", None).await.unwrap();
    let before = json(&String::from_utf8(quota.take_snapshot().unwrap().0).unwrap());
    let unknown = json!({ "vendor": "claude", "state": "unknown", "login": "unknown", "quota_known": true,
                          "quota_gate": 0.85, "windows": [], "cli": "unknown" });
    assert_eq!(before, json!({ "accounts": [unknown] }));
    app.check_accounts(pb::CheckAccountsRequest::default()).await.unwrap();
    let event = next(&mut quota).await;
    let mut checked = json(&text(&event));
    for time in ["updated_at", "checked_at"] {
        assert!(checked.as_object_mut().unwrap().remove(time).is_some_and(|at| at.is_string()), "{time}: {checked}");
    }
    let want = json!({ "vendor": "claude", "state": "needs_login", "login": "logged_out", "quota_known": true,
                       "quota_gate": 0.85, "windows": [], "cli": "installed", "check_outcome": "ok" });
    assert_eq!((event.kind, checked), ("quota.account_changed", want));

    let mut events = login_events(&host).await;
    // Held before its prompt, so that the first state is not replaced by the second.
    pipe(&host, "home/prompt-gate");
    let id = app.start_login(start_request(Vendor::VENDOR_CLAUDE)).await.unwrap().login_id;
    let started = next(&mut events).await;
    let gate = host.path("home/prompt-gate");
    tokio::task::spawn_blocking(move || fs::write(gate, "go\n").unwrap()).await.unwrap();
    let waiting = next(&mut events).await;
    assert_eq!((started.kind, waiting.kind), ("login.progress", "login.progress"));
    assert_eq!(json(&text(&started)), json!({ "vendor": "claude", "login_id": id, "state": "started" }));
    let prompt = "Open https://example.test/oauth?a=1&b=2 and paste the code";
    let want = json!({ "vendor": "claude", "login_id": id, "state": "waiting", "prompt": prompt });
    assert_eq!(json(&text(&waiting)), want);
    host.stop().await;
}

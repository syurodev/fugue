//! Sessions of accounts other than the machine's own login: the home each one's vendor is given,
//! and what refuses a start, a resume and a message. The sessions are seeded as an earlier host
//! left them, with a made-up account and a vendor that is not there.

use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{AccountState, CheckOutcome, FailureClass, Init, LoginState, Observation, TurnEnd};
use fugue_vendorstore::Session;

use super::*;
use crate::services::workspace::account_settings;

pub(super) const EXTRA: &str = "work";

/// A stopped session of `account` that a resume takes back.
pub(super) async fn seeded(data: &Data, id: &str, account: &str) {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let records = VendorStore::new(Arc::clone(&data.store), data.vault.clone(), clock, Arc::new(OsRandom), Config::default()).unwrap();
    let session = Session {
        id: id.to_owned(),
        vendor: "claude".to_owned(),
        account_id: account.to_owned(),
        role: "assistant".to_owned(),
        state: "starting".to_owned(),
        workspace_id: data.workspace.clone(),
        workspace_root: "repo".to_owned(),
        resume_handle: HANDLE.to_owned(),
        ..Session::default()
    };
    records.create_session(session).await.unwrap();
}

/// A host whose configuration names `work`, with a signed-in vendor and one session of it.
pub(super) async fn configured(sessions: &[(&str, &str)]) -> Host {
    let data = Data::new().await;
    for (id, account) in sessions {
        seeded(&data, id, account).await;
    }
    let vendor = Arc::new(Vendor::default());
    *vendor.configured.lock().unwrap() = (true, vec![EXTRA.to_owned()]);
    *vendor.login.lock().unwrap() = LoginState::LoggedIn;
    Host::over(data, vendor).await
}

pub(super) fn no_target() -> ops::Target {
    ops::Target { workspace_id: String::new(), root_name: String::new(), profile: start::Profile::default() }
}

pub(super) async fn resume(host: &Host, command: &str, session: &str) -> Result<view::View, failure::Failed> {
    host.service.resume_command(command, session, no_target()).await
}

fn steering() -> ops::Message {
    ops::Message { session_id: "s-work".to_owned(), text: "steer".to_owned(), attachments: Vec::new(), files: Vec::new() }
}

pub(super) fn home_of(host: &Host, account: &str) -> String {
    host.data.dir.join("data/vendor-homes/claude").join(account).to_string_lossy().into_owned()
}

pub(super) fn started_homes(host: &Host) -> Vec<String> {
    host.vendor.specs.lock().unwrap().iter().map(|spec| spec.home.config_dir.clone()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_session_gets_the_home_of_its_own_account() {
    let host = configured(&[("s-work", EXTRA), ("s-own", "default")]).await;
    // The fake vendor keeps one output, so each session is closed before the next one starts.
    resume(&host, "resume-1", "s-work").await.unwrap();
    assert!(host.service.close_command("close-1", "s-work").await.unwrap());
    resume(&host, "resume-2", "s-own").await.unwrap();
    assert!(host.service.close_command("close-2", "s-own").await.unwrap());
    let started = host.session().await;
    // Nothing of one account reaches the other: the machine's own login has no home set at all.
    assert_eq!(started_homes(&host), vec![home_of(&host, EXTRA), String::new(), String::new()]);
    assert_eq!(host.transcripts.records().snapshot(&started).await.unwrap().account_id, "default");
    // Only the extra account was asked about, and once: the own one is started without a question.
    assert_eq!(*host.vendor.probed.lock().unwrap(), vec![home_of(&host, EXTRA)]);
    let mode = fs::metadata(home_of(&host, EXTRA)).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    assert_eq!(host.accounts.account("claude", EXTRA).unwrap().login, LoginState::LoggedIn);
    host.stop().await;
}

/// Each way an extra account is not usable: nothing starts, no other account is taken, and the
/// same command works once the reason is gone.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_that_may_not_be_used_starts_nothing() {
    type Break = fn(&Vendor);
    let cases: [(&str, Break, &str); 4] = [
        ("not named", |vendor| vendor.configured.lock().unwrap().1 = vec!["other".to_owned()], failure::ACCOUNT_NOT_CONFIGURED),
        ("not opted in", |vendor| vendor.configured.lock().unwrap().0 = false, failure::ACCOUNT_NOT_CONFIGURED),
        ("signed out", |vendor| *vendor.login.lock().unwrap() = LoginState::LoggedOut, failure::ACCOUNT_SIGNED_OUT),
        ("unchecked", |vendor| *vendor.login.lock().unwrap() = LoginState::Unknown, failure::ACCOUNT_UNCHECKED),
    ];
    for (name, spoil, message) in cases {
        let host = configured(&[("s-work", EXTRA)]).await;
        spoil(&host.vendor);
        let refused = resume(&host, "resume-1", "s-work").await.unwrap_err();
        assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, message), "{name}");
        let refused = host.send("send-1", "s-work", "hello").await.unwrap_err();
        assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, message), "{name}, by a message");
        assert!(started_homes(&host).is_empty() && host.vendor.sent().is_empty(), "{name}");
        *host.vendor.configured.lock().unwrap() = (true, vec![EXTRA.to_owned()]);
        *host.vendor.login.lock().unwrap() = LoginState::LoggedIn;
        // The refusals kept no outcome and claimed nothing.
        host.send("send-1", "s-work", "hello").await.unwrap();
        assert_eq!(host.vendor.sent(), ["hello"], "{name}");
        assert_eq!(started_homes(&host), vec![home_of(&host, EXTRA)], "{name}");
        host.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_of_another_vendor_is_no_session_of_a_claude_account() {
    let host = configured(&[]).await;
    let info = Session { id: "s".to_owned(), vendor: "codex".to_owned(), account_id: EXTRA.to_owned(), ..Session::default() };
    let refused = host.service.account_for_launch(&info, &host.data.dir).await.unwrap_err();
    assert_eq!(refused.message(), failure::ACCOUNT_NOT_CONFIGURED);
    host.stop().await;
}

fn own_state(host: &Host) -> AccountState {
    host.accounts.account("claude", "default").unwrap().state
}

/// Whatever the host has seen of the machine's own login and whatever its status command would
/// say, the CLI is started and left to report it, and nothing is asked before it.
#[tokio::test(flavor = "multi_thread")]
async fn the_machines_own_login_is_never_refused() {
    type Seen = fn(&Accounts);
    let seen: [(&str, Seen); 3] = [
        ("never checked", |_| {}),
        ("logged out", |accounts| {
            let began = accounts.begin_check();
            accounts.observe_login("claude", "default", began, LoginState::LoggedOut);
        }),
        ("needs login", |accounts| accounts.observe_failure("claude", "default", FailureClass::Auth)),
    ];
    for (name, see) in seen {
        for status in [LoginState::Unknown, LoginState::LoggedOut] {
            let host = configured(&[("s-own", "default")]).await;
            see(&host.accounts);
            *host.vendor.login.lock().unwrap() = status;
            // A status command that hangs is not run.
            host.vendor.login_gate.hold();
            let started = tokio::time::timeout(Duration::from_secs(30), async {
                resume(&host, "resume-1", "s-own").await.unwrap();
                host.send("send-1", "s-own", "hello").await.unwrap();
            });
            assert!(started.await.is_ok(), "{name}, {status:?}");
            assert_eq!((started_homes(&host), host.vendor.sent()), (vec![String::new()], vec!["hello".to_owned()]), "{name}");
            assert!(host.vendor.probed.lock().unwrap().is_empty(), "{name}, {status:?}");
            host.vendor.login_gate.release();
            host.stop().await;
        }
    }
}

fn ended(turn: &str, outcome: &str) -> Observation {
    let end = TurnEnd { turn_id: turn.to_owned(), outcome: outcome.to_owned(), ..TurnEnd::default() };
    Observation { turn_end: Some(end), ..Observation::default() }
}

/// Sends `text` and returns once the turn the vendor names `turn` has ended as `observations`
/// say.
async fn turn_of(host: &Host, session: &str, command: &str, observations: Vec<Observation>) {
    let ends = |journal: Vec<fugue_vendorstore::RecordedEvent>| journal.iter().filter(|e| e.kind == "VendorTurnEnded").count();
    let before = ends(host.journal(session).await);
    host.send(command, session, command).await.unwrap();
    for observation in observations {
        host.vendor.emit(observation);
    }
    let seen = tokio::time::timeout(Duration::from_secs(30), async {
        while ends(host.journal(session).await) == before {
            tokio::task::yield_now().await;
        }
    });
    assert!(seen.await.is_ok(), "{command}: the turn did not end");
}

/// A turn that ran to its end says the account is signed in. One that failed says nothing, and
/// neither does one in which the sign-in was refused, however it ended.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_works_clears_needs_login() {
    let host = configured(&[]).await;
    let session = host.session().await;
    let refused = || Observation { auth_failed: true, ..Observation::default() };
    turn_of(&host, &session, "send-1", vec![refused(), ended("turn-1", "completed")]).await;
    assert_eq!(own_state(&host), AccountState::NeedsLogin, "a refused sign-in in a turn that completed");
    turn_of(&host, &session, "send-2", vec![ended("turn-2", "failed")]).await;
    assert_eq!(own_state(&host), AccountState::NeedsLogin, "a turn that failed");
    turn_of(&host, &session, "send-3", vec![ended("turn-3", "completed")]).await;
    assert_ne!(own_state(&host), AccountState::NeedsLogin);
    assert_eq!(host.accounts.account("claude", "default").unwrap().login, LoginState::LoggedIn);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_of_one_account_says_nothing_of_another() {
    let host = configured(&[("s-work", EXTRA)]).await;
    host.accounts.observe_failure("claude", "default", FailureClass::Auth);
    resume(&host, "resume-1", "s-work").await.unwrap();
    turn_of(&host, "s-work", "send-1", vec![ended("turn-1", "completed")]).await;
    assert_eq!(own_state(&host), AccountState::NeedsLogin);
    host.stop().await;
}

/// A key or a helper of a project shows only from inside it, so the CLI is asked there.
#[tokio::test(flavor = "multi_thread")]
async fn an_extra_account_is_checked_in_the_directory_of_its_session() {
    let host = configured(&[("s-work", EXTRA)]).await;
    resume(&host, "resume-1", "s-work").await.unwrap();
    let cwd = host.vendor.specs.lock().unwrap()[0].cwd.clone();
    assert_eq!(*host.vendor.probed_in.lock().unwrap(), vec![cwd.clone()]);
    assert!(host.service.close_command("close-1", "s-work").await.unwrap());
    *host.vendor.key_in.lock().unwrap() = Some(cwd);
    let refused = resume(&host, "resume-2", "s-work").await.unwrap_err();
    assert_eq!(refused.message(), failure::ACCOUNT_BORROWED);
    let refused = host.send("send-1", "s-work", "hello").await.unwrap_err();
    assert_eq!(refused.message(), failure::ACCOUNT_BORROWED, "resumed by a send");
    assert!(started_homes(&host).len() == 1 && host.vendor.sent().is_empty());
    host.stop().await;
}

/// The session says with its first turn what key it runs on: one of an extra account that names
/// one is ended, one of the machine's own login goes on.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_says_it_runs_on_a_key_is_ended_for_an_extra_account() {
    let keyed = || Observation { init: Some(Init { on_key: true, ..Init::default() }), ..Observation::default() };
    let host = configured(&[("s-work", EXTRA), ("s-own", "default")]).await;
    resume(&host, "resume-1", "s-own").await.unwrap();
    turn_of(&host, "s-own", "send-1", vec![keyed(), ended("turn-1", "completed")]).await;
    assert_eq!(host.state("s-own").await, "ready");
    assert!(host.service.close_command("close-1", "s-own").await.unwrap());

    resume(&host, "resume-2", "s-work").await.unwrap();
    turn_of(&host, "s-work", "send-2", vec![keyed()]).await;
    host.until("s-work", |event| event.kind == "VendorSessionClosed").await;
    let journal = host.journal("s-work").await;
    let end = journal.iter().find(|event| event.kind == "VendorTurnEnded").unwrap();
    assert_eq!((end.metadata.outcome.as_str(), end.metadata.failure_code.as_str()), ("failed", "auth"));
    assert!(journal.iter().any(|event| event.metadata.item_kind == "notice"), "the user is told why");
    assert_eq!(host.accounts.account("claude", EXTRA).unwrap().state, AccountState::NeedsLogin);
    assert_eq!(host.vendor.closes.load(Ordering::SeqCst), 2);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_extra_account_without_its_own_sign_in_starts_nothing() {
    let host = configured(&[("s-work", EXTRA)]).await;
    host.vendor.borrowed.store(true, Ordering::SeqCst);
    let refused = resume(&host, "resume-1", "s-work").await.unwrap_err();
    assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, failure::ACCOUNT_BORROWED));
    assert!(started_homes(&host).is_empty());
    assert_eq!(host.accounts.account("claude", EXTRA).unwrap().state, AccountState::NeedsLogin);
    host.vendor.borrowed.store(false, Ordering::SeqCst);
    resume(&host, "resume-1", "s-work").await.unwrap();
    host.stop().await;
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn a_status_command_that_hangs_is_given_up_after_ten_seconds() {
    let host = configured(&[("s-work", EXTRA)]).await;
    host.vendor.login_gate.hold();
    let service = Arc::clone(&host.service);
    let resuming = tokio::spawn(async move { service.resume_command("resume-1", "s-work", no_target()).await });
    host.vendor.login_gate.entered.notified().await;
    let time = freeze_time();
    tokio::time::advance(Duration::from_millis(9_900)).await;
    run_others().await;
    assert!(!resuming.is_finished() && !host.vendor.probe_canceled.load(Ordering::SeqCst));
    tokio::time::advance(Duration::from_millis(200)).await;
    // With the clock still: only the limit can have told the probe to stop.
    let began = std::time::Instant::now();
    while !host.vendor.probe_canceled.load(Ordering::SeqCst) && began.elapsed() < Duration::from_secs(5) {
        tokio::task::yield_now().await;
    }
    assert!(host.vendor.probe_canceled.load(Ordering::SeqCst), "not given up after ten seconds");
    drop(time);
    tokio::time::resume();
    assert_eq!(resuming.await.unwrap().unwrap_err().message(), failure::ACCOUNT_UNCHECKED);
    assert!(started_homes(&host).is_empty());
    let account = host.accounts.account("claude", EXTRA).unwrap();
    assert_eq!((account.check_failed, account.check_outcome), (true, CheckOutcome::TimedOut));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vault_locked_while_the_account_is_checked_starts_nothing() {
    let host = configured(&[("s-work", EXTRA)]).await;
    host.vendor.login_gate.hold();
    let service = Arc::clone(&host.service);
    let resuming = tokio::spawn(async move { service.resume_command("resume-1", "s-work", no_target()).await });
    host.vendor.login_gate.entered.notified().await;
    host.data.vault.lock();
    host.vendor.login_gate.release();
    assert_eq!(resuming.await.unwrap().unwrap_err().code, Code::VendorVaultLocked);
    assert!(started_homes(&host).is_empty());
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.stop().await;
}

/// A running session of an account taken out of the configuration takes no message; it can still
/// be interrupted and closed.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_session_of_a_removed_account_takes_no_message() {
    let host = configured(&[("s-work", EXTRA)]).await;
    resume(&host, "resume-1", "s-work").await.unwrap();
    host.send("send-1", "s-work", "first").await.unwrap();
    host.vendor.configured.lock().unwrap().1.clear();
    let refused = host.send("send-2", "s-work", "second").await.unwrap_err();
    assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, failure::ACCOUNT_REMOVED));
    let refused = host.service.steer_command("steer-1", steering()).await.unwrap_err();
    assert_eq!(refused.message(), failure::ACCOUNT_REMOVED);
    assert_eq!(host.vendor.sent(), ["first"]);
    assert!(host.vendor.steered().is_empty());
    // Back in the configuration, the refused command goes through.
    host.vendor.configured.lock().unwrap().1.push(EXTRA.to_owned());
    host.service.steer_command("steer-1", steering()).await.unwrap();
    assert_eq!(host.vendor.steered(), ["turn-1:steer"]);
    host.vendor.configured.lock().unwrap().1.clear();
    assert!(host.service.interrupt_command("stop-1", "s-work").await.unwrap());
    assert!(host.service.close_command("close-1", "s-work").await.unwrap());
    host.stop().await;
}

/// Without both opt-ins the configuration names no extra account.
#[tokio::test(flavor = "multi_thread")]
async fn extra_accounts_count_only_with_both_opt_ins() {
    let data = Data::new().await;
    let fugue = data.dir.join("home/Fugue");
    fs::DirBuilder::new().mode(0o700).recursive(true).create(&fugue).unwrap();
    let cases = [("", false), ("multi_account_enabled = true", false), ("multi_account_terms_accepted = true", false)];
    let both = ("multi_account_enabled = true\nmulti_account_terms_accepted = true", true);
    for (opted, enabled) in cases.into_iter().chain([both]) {
        let text = format!("[host]\n{opted}\n[host.extra_accounts]\nclaude = [\"work\"]\ncodex = [\"other\"]\n");
        fs::write(fugue.join("config.toml"), text).unwrap();
        fs::set_permissions(fugue.join("config.toml"), fs::Permissions::from_mode(0o600)).unwrap();
        let configured = account_settings(&spaces::model(&data.dir)).unwrap();
        assert_eq!((configured.enabled, configured.claude), (enabled, vec![EXTRA.to_owned()]), "{opted}");
    }
    let _ = fs::remove_dir_all(&data.dir);
}

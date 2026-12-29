//! A session against the fake CLI of `testdata/fake-claude.sh`: turns, permission round trips and
//! live controls. The fake runs in a temporary directory without a scope; nothing reads the real
//! configuration of any CLI.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_platform::ids::Sequence;
use fugue_platform::redact::Secret;
use fugue_process::ProcessHost;
use fugue_vendor_contract::{AccountHome, Adapter, Admit, CloseReason, Decision, Input, Observation, Session, StartSpec};

use super::Plain;
use crate::{ClaudeAdapter, ClaudeConfig, ClaudeEvents, ClaudeSession};

/// Nothing holds the answer back.
pub(super) fn admitted() -> Admit {
    Box::new(|| true)
}

pub(super) struct Dir(pub(super) PathBuf);

impl Dir {
    pub(super) fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("fugue-claude-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    pub(super) fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name)).unwrap_or_default()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn config(dir: &Dir) -> ClaudeConfig {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let processes = ProcessHost::new(path.clone(), |_| {});
    let mut config = ClaudeConfig::new(processes, Arc::new(Plain), Arc::new(Sequence::new("id")));
    config.host_env = vec![
        ("PATH".into(), path),
        ("HOME".into(), dir.0.clone().into()),
        ("ANTHROPIC_API_KEY".into(), OsString::from("must-not-reach-the-child")),
    ];
    config.binary = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/fake-claude.sh");
    config.listing_dir = dir.0.join("listing");
    config
}

pub(super) fn spec(dir: &Dir, scenario: &str) -> StartSpec {
    StartSpec {
        session_id: format!("session-{scenario}"),
        cwd: dir.0.clone(),
        home: AccountHome { config_dir: format!("/nonexistent/{scenario}") },
        has_title: true,
        ..StartSpec::default()
    }
}

pub(super) async fn open(dir: &Dir, scenario: &str) -> (ClaudeSession, ClaudeEvents) {
    let session = ClaudeAdapter::new(config(dir)).open(&spec(dir, scenario)).await.unwrap();
    let events = session.events().unwrap();
    (session, events)
}

pub(super) async fn until(events: &mut ClaudeEvents, mut found: impl FnMut(&Observation) -> bool) -> Vec<Observation> {
    let mut seen = Vec::new();
    loop {
        let observation = events.recv().await.expect_or_panic();
        let done = found(&observation);
        seen.push(observation);
        if done {
            return seen;
        }
    }
}

trait Expect<T> {
    fn expect_or_panic(self) -> T;
}

impl<T> Expect<T> for Option<T> {
    fn expect_or_panic(self) -> T {
        match self {
            Some(value) => value,
            None => panic!("the events ended"),
        }
    }
}

pub(super) fn input(text: &str) -> Input {
    Input { text: text.to_owned(), ..Input::default() }
}

/// The lines the fake read that hold `needle`.
pub(super) fn written(dir: &Dir, needle: &str) -> usize {
    dir.read("stdin.jsonl").lines().filter(|line| line.contains(needle)).count()
}

#[tokio::test]
async fn a_turn_streams_and_ends_and_the_child_sees_only_allowed_variables() {
    let dir = Dir::new();
    let mut start = spec(&dir, "turn");
    start.session_token = Secret::new("token-1".to_owned());
    let session = ClaudeAdapter::new(config(&dir)).open(&start).await.unwrap();
    let mut events = session.events().unwrap();
    assert!(session.events().is_none());

    let turn = session.send(input("hi")).await.unwrap();
    let seen = until(&mut events, |o| o.turn_end.is_some()).await;
    let texts: Vec<&str> = seen.iter().filter_map(|o| o.partial.as_ref()).map(|p| p.text.as_str()).collect();
    assert_eq!(texts, ["hel", "hello"]);
    assert_eq!(seen.last().unwrap().turn_end.as_ref().unwrap().turn_id, turn.id);

    let env = dir.read("env.txt");
    assert!(env.contains("FUGUE_SESSION_TOKEN=token-1") && env.contains("TERM=dumb"));
    assert!(!env.contains("must-not-reach-the-child"));
    let argv = dir.read("argv.txt");
    assert!(argv.ends_with("--permission-prompt-tool\nstdio\n") && !argv.contains("token-1"));

    session.close(CloseReason::UserRequest).await.unwrap();
    while events.recv().await.is_some() {}
    assert!(session.tree_empty().unwrap());
    assert_eq!(session.send(input("again")).await.unwrap_err().code(), Code::FailedPrecondition);
}

#[tokio::test]
async fn a_permission_request_waits_for_the_answer_and_takes_one() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "ask").await;
    session.send(input("clean up")).await.unwrap();
    let seen = until(&mut events, |o| o.server_request.is_some()).await;
    let request = seen.last().unwrap().server_request.clone().unwrap();
    assert!(request.detail.reveal().contains("rm -rf build"));
    assert!(!format!("{:?}", seen.last().unwrap()).contains("rm -rf"));

    let allow = Decision { allow: true, allow_session: true, ..Decision::default() };
    assert_eq!(session.resolve("unknown", allow.clone(), admitted()).await.unwrap_err().code(), Code::FailedPrecondition);
    // A round trip of the CLI after the request: nothing was answered by itself before it.
    session.mcp_status().await.unwrap();
    assert_eq!(written(&dir, "control_response"), 0);

    session.resolve(&request.request_id, allow.clone(), admitted()).await.unwrap();
    until(&mut events, |o| o.turn_end.is_some()).await;
    assert_eq!(written(&dir, "control_response"), 1);
    // The session grant stays in the session, whatever the vendor suggested.
    assert_eq!(written(&dir, r#""destination":"session""#), 1);
    assert_eq!(written(&dir, "projectSettings"), 0);
    let again = session.resolve(&request.request_id, allow, admitted()).await.unwrap_err();
    assert_eq!(again.code(), Code::FailedPrecondition);
    session.close(CloseReason::UserRequest).await.unwrap();
}

#[tokio::test]
async fn a_request_nobody_can_be_asked_about_is_refused_at_once() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "elicit").await;
    session.send(input("sign in")).await.unwrap();
    until(&mut events, |o| o.records.iter().any(|r| r.id.starts_with("notice-"))).await;
    // A round trip after it: the refusal is written by then.
    while written(&dir, r#""request_id":"cli-9""#) == 0 {
        session.mcp_status().await.unwrap();
    }
    assert_eq!(written(&dir, r#""subtype":"error""#), 1);
    assert_eq!(session.resolve("cli-9", Decision::default(), admitted()).await.unwrap_err().code(), Code::FailedPrecondition);
    session.close(CloseReason::UserRequest).await.unwrap();
}

#[tokio::test]
async fn an_answer_held_back_at_the_write_reaches_the_cli_as_a_failure() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "ask").await;
    session.send(input("clean up")).await.unwrap();
    until(&mut events, |o| o.server_request.is_some()).await;
    let allow = Decision { allow: true, allow_session: true, ..Decision::default() };
    session.resolve("cli-1", allow, Box::new(|| false)).await.unwrap();
    session.mcp_status().await.unwrap();
    assert_eq!((written(&dir, r#""subtype":"error""#), written(&dir, r#""behavior":"allow""#)), (1, 0));
    assert_eq!(session.permission_mode(), "");
    session.close(CloseReason::UserRequest).await.unwrap();
}

/// The CLI changes its mode on the answer and says so only later, if at all.
#[tokio::test]
async fn a_grant_of_edits_changes_the_mode_the_session_reports() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "ask-edits").await;
    session.send(input("edit")).await.unwrap();
    until(&mut events, |o| o.server_request.is_some()).await;
    assert_ne!(session.permission_mode(), "acceptEdits");
    let allow = Decision { allow: true, allow_session: true, ..Decision::default() };
    session.resolve("cli-1", allow, admitted()).await.unwrap();
    assert_eq!(session.permission_mode(), "acceptEdits");
    session.close(CloseReason::UserRequest).await.unwrap();
}

/// The check is the last thing before the write: asked while the answer still waits for the lock,
/// it would let through what changed during the wait.
// One thread: the steps below rely on it.
#[tokio::test]
async fn an_answer_is_admitted_only_once_it_holds_the_write_lock() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "ask").await;
    session.send(input("clean up")).await.unwrap();
    until(&mut events, |o| o.server_request.is_some()).await;
    let held = session.write_lock().lock_owned().await;
    let asked = Arc::new(AtomicBool::new(false));
    let (seen, write) = (Arc::clone(&asked), session.write_lock());
    let admit: Admit = Box::new(move || {
        seen.store(true, Ordering::SeqCst);
        write.try_lock().is_err()
    });
    let mut resolving = session.resolve("cli-1", Decision { allow: true, ..Decision::default() }, admit);
    assert!(futures::poll!(resolving.as_mut()).is_pending());
    // The task of the answer gets as far as it can: to the lock.
    for _ in 0..64 {
        tokio::task::yield_now().await;
    }
    assert!(!asked.load(Ordering::SeqCst), "asked before the lock was held");
    drop(held);
    resolving.await.unwrap();
    assert!(asked.load(Ordering::SeqCst));
    session.mcp_status().await.unwrap();
    assert_eq!(written(&dir, r#""behavior":"allow""#), 1);
    session.close(CloseReason::UserRequest).await.unwrap();
}

/// A request under an id in use cannot be told from the first by its answer.
#[tokio::test]
async fn an_id_used_again_is_refused_while_the_first_waits_and_after_its_answer() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "again").await;
    session.send(input("look")).await.unwrap();
    let seen = until(&mut events, |o| !o.cancelled_request_id.is_empty()).await;
    assert_eq!(seen.iter().filter(|o| o.server_request.is_some()).count(), 1);
    // The first card ended with the refusal: its answer goes nowhere.
    session.resolve("cli-1", Decision { allow: true, ..Decision::default() }, admitted()).await.unwrap();
    session.mcp_status().await.unwrap();
    assert_eq!((written(&dir, r#""subtype":"error""#), written(&dir, r#""behavior":"allow""#)), (1, 0));
    session.close(CloseReason::UserRequest).await.unwrap();

    let dir = Dir::new();
    let (session, mut events) = open(&dir, "ask").await;
    session.send(input("clean up")).await.unwrap();
    until(&mut events, |o| o.server_request.is_some()).await;
    session.resolve("cli-1", Decision::default(), admitted()).await.unwrap();
    until(&mut events, |o| o.turn_end.is_some()).await;
    session.send(input("again")).await.unwrap();
    while written(&dir, r#""subtype":"error""#) == 0 {
        session.mcp_status().await.unwrap();
    }
    assert_eq!(session.resolve("cli-1", Decision::default(), admitted()).await.unwrap_err().code(), Code::FailedPrecondition);
    session.close(CloseReason::UserRequest).await.unwrap();
}

#[tokio::test]
async fn an_answer_to_a_withdrawn_request_writes_nothing_and_succeeds() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "withdraw").await;
    session.send(input("look")).await.unwrap();
    until(&mut events, |o| !o.cancelled_request_id.is_empty()).await;
    session.resolve("cli-1", Decision { allow: true, ..Decision::default() }, admitted()).await.unwrap();
    session.mcp_status().await.unwrap();
    assert_eq!(written(&dir, "control_response"), 0);
    session.close(CloseReason::UserRequest).await.unwrap();
}

#[tokio::test]
async fn an_answer_the_cli_never_echoes_is_reported() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "ask-mute").await;
    session.send(input("clean up")).await.unwrap();
    until(&mut events, |o| o.server_request.is_some()).await;
    tokio::time::pause();
    session.resolve("cli-1", Decision::default(), admitted()).await.unwrap();
    let seen = until(&mut events, |o| o.records.iter().any(|r| r.id.starts_with("notice-unacknowledged-"))).await;
    assert!(!seen.is_empty());
    tokio::time::resume();
    session.close(CloseReason::UserRequest).await.unwrap();
}

#[tokio::test]
async fn the_live_controls_round_trip() {
    let dir = Dir::new();
    let mut start = spec(&dir, "controls");
    start.permission_mode = "plan".to_owned();
    start.effort = "medium".to_owned();
    let session = ClaudeAdapter::new(config(&dir)).open(&start).await.unwrap();
    assert_eq!(session.permission_mode(), "plan");
    assert_eq!(session.set_permission_mode("acceptEdits").await.unwrap().mode, "acceptEdits");
    assert_eq!(session.set_permission_mode("bypassPermissions").await.unwrap_err().code(), Code::VendorInvalidMode);
    assert_eq!(written(&dir, "bypassPermissions"), 0);
    session.set_model("opus").await.unwrap();
    assert_eq!(session.set_effort("high").await.unwrap(), "high");
    // The fake keeps its level: the level read back decides.
    assert_eq!(session.set_effort("max").await.unwrap_err().code(), Code::VendorEffortUnsupported);
    assert_eq!(session.context_usage().await.unwrap().used_tokens, 10);
    assert_eq!(session.mcp_status().await.unwrap()[0].name, "fugue");
    session.stop_task("task-1").await.unwrap();
    // A server with no name is not asked for.
    assert_eq!(session.mcp_reconnect("").await.unwrap_err().code(), Code::InvalidArgument);
    session.mcp_status().await.unwrap();
    assert_eq!(written(&dir, "mcp_reconnect"), 0);
    session.close(CloseReason::HostStop).await.unwrap();
}

#[tokio::test]
async fn a_long_first_prompt_gets_a_title() {
    let dir = Dir::new();
    let mut start = spec(&dir, "title");
    start.has_title = false;
    let session = ClaudeAdapter::new(config(&dir)).open(&start).await.unwrap();
    let mut events = session.events().unwrap();
    session.send(input("a prompt long enough for a title")).await.unwrap();
    let seen = until(&mut events, |o| !o.title.is_empty()).await;
    assert_eq!(seen.last().unwrap().title, "A fake title");
    session.close(CloseReason::UserRequest).await.unwrap();
}

#[tokio::test]
async fn probe_and_listing_run_the_cli_and_stop_it() {
    let dir = Dir::new();
    let adapter = ClaudeAdapter::new(config(&dir));
    let home = AccountHome { config_dir: "/nonexistent/turn".to_owned() };
    let probe = adapter.probe(&home, &tokio_util::sync::CancellationToken::new()).await.unwrap();
    assert_eq!(probe.version, "2.1.331");
    let models = adapter.list_models(&home).await.unwrap();
    assert_eq!(models.len(), 1);
    assert!(dir.read("listing/argv.txt").contains("--strict-mcp-config"));
    // The neutral directory is made for the owner alone.
    let listing = std::fs::metadata(dir.0.join("listing")).unwrap();
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&listing.permissions()) & 0o777, 0o700);
}

/// The status command runs in the directory given, so that what a project's settings give the CLI
/// is seen.
#[tokio::test]
async fn a_status_is_asked_in_the_directory_of_a_session() {
    let dir = Dir::new();
    std::fs::write(dir.0.join("key-here"), "").unwrap();
    let adapter = ClaudeAdapter::new(config(&dir));
    let home = AccountHome { config_dir: "/nonexistent/turn".to_owned() };
    let cancel = tokio_util::sync::CancellationToken::new();
    assert!(adapter.probe(&home, &cancel).await.unwrap().own_sign_in);
    assert!(!adapter.probe_in(&home, &dir.0, &cancel).await.unwrap().own_sign_in);
}

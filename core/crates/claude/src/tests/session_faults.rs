//! What goes wrong: no handshake, a refusal, a hung turn, a frame over the limit and a caller or a
//! host that goes away.

use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{Adapter, CloseReason, Session};
use futures::FutureExt;

use super::session::{config, input, open, spec, until, written, Dir};
use crate::ClaudeAdapter;

#[tokio::test(start_paused = true)]
async fn a_cli_that_never_answers_times_out_and_is_stopped() {
    let dir = Dir::new();
    let mut config = config(&dir);
    config.handshake_timeout = Duration::from_secs(30);
    let started = ClaudeAdapter::new(config).open(&spec(&dir, "silent")).await;
    let Err(error) = started else { panic!("the start succeeded") };
    assert_eq!(error.code(), Code::DeadlineExceeded);
}

#[tokio::test]
async fn a_refused_initialize_fails_without_the_vendor_text() {
    let dir = Dir::new();
    let (tell, told) = std::sync::mpsc::channel();
    let started = ClaudeAdapter::new(config(&dir))
        .open_recorded(&spec(&dir, "reject"), move |owner| {
            let _ = tell.send(owner.identity().pid);
        })
        .await;
    let Err(error) = started else { panic!("the start succeeded") };
    assert!(told.try_recv().unwrap() > 1);
    assert_eq!(error.code(), Code::FailedPrecondition);
    assert!(!format!("{error} {error:?}").contains("vendor-secret-text"));
}

/// The host holds its peer checks from this call until the process is registered, so it must
/// not come before the probe, which may take long.
#[tokio::test]
async fn the_host_is_told_of_the_spawn_after_the_probe() {
    let dir = Dir::new();
    let (bin, home) = (dir.0.join("bin"), dir.0.join("turn"));
    std::fs::create_dir(&bin).unwrap();
    std::fs::create_dir(&home).unwrap();
    let fake = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/fake-claude.sh");
    std::os::unix::fs::symlink(fake, bin.join("claude")).unwrap();
    let mut config = config(&dir);
    config.binary = std::path::PathBuf::new();
    let mut path = bin.into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    config.host_env[0].1 = path;
    let mut start = spec(&dir, "turn");
    start.home.config_dir = home.to_string_lossy().into_owned();

    let (tell, told) = std::sync::mpsc::channel();
    let probed = home.join("probed");
    let spawning: fugue_vendor_contract::Spawning = Box::new(move || {
        let _ = tell.send(probed.exists());
        Box::new(|_| {})
    });
    let session = Adapter::start(&ClaudeAdapter::new(config), &start, spawning).await.unwrap();
    assert!(told.try_recv().unwrap(), "told of the spawn before the probe");
    session.close(CloseReason::UserRequest).await.unwrap();
}

#[tokio::test]
async fn a_relative_working_directory_is_refused() {
    let dir = Dir::new();
    let mut start = spec(&dir, "turn");
    start.cwd = "relative".into();
    let Err(error) = ClaudeAdapter::new(config(&dir)).open(&start).await else { panic!("the start succeeded") };
    assert_eq!(error.code(), Code::InvalidArgument);
}

#[tokio::test]
async fn a_turn_that_ignores_the_interrupt_stops_the_session() {
    let dir = Dir::new();
    let (session, _events) = open(&dir, "hang").await;
    let turn = session.send(input("work")).await.unwrap();
    assert_eq!(session.send(input("more")).await.unwrap_err().code(), Code::FailedPrecondition);
    session.steer(&turn, input("also this")).await.unwrap();
    tokio::time::pause();
    assert_eq!(session.interrupt(&turn).await.unwrap_err().code(), Code::DeadlineExceeded);
    assert_eq!(session.steer(&turn, input("late")).await.unwrap_err().code(), Code::FailedPrecondition);
    assert!(session.tree_empty().unwrap());
}

#[tokio::test]
async fn a_refused_control_keeps_the_vendor_text_out() {
    let dir = Dir::new();
    let (session, _events) = open(&dir, "turn").await;
    let error = session.set_model("opus").await.unwrap_err();
    assert_eq!(error.code(), Code::FailedPrecondition);
    assert!(!format!("{error} {error:?}").contains("vendor-secret-text"));
    session.close(CloseReason::UserRequest).await.unwrap();
}

#[tokio::test]
async fn a_frame_over_the_limit_ends_the_session() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "flood").await;
    session.send(input("go")).await.unwrap();
    while events.recv().await.is_some() {}
    assert_eq!(session.send(input("again")).await.unwrap_err().code(), Code::FrameTooLarge);
    let proof = session.close(CloseReason::ActorFailure).await.unwrap();
    assert_ne!(proof.reason.as_str(), "pipe_held_open");
    // The stop's interrupt is answered after the frame, and its answer is found there.
    assert!(session.stop_answered());
}

#[tokio::test]
async fn a_send_the_caller_abandons_still_writes_its_whole_line() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "turn").await;
    // Longer than a pipe holds, so that a write the caller could abandon is half done when it does.
    assert!(session.send(input(&"x".repeat(200_000))).now_or_never().is_none());
    until(&mut events, |o| o.turn_end.is_some()).await;
    session.send(input("next")).await.unwrap();
    until(&mut events, |o| o.turn_end.is_some()).await;
    assert_eq!(written(&dir, r#""type":"user""#), 2);
    session.close(CloseReason::UserRequest).await.unwrap();
}

#[tokio::test]
async fn a_dropped_session_stops_its_process() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "turn").await;
    drop(session);
    // The events end once the stream did.
    while events.recv().await.is_some() {}
}

#[tokio::test]
async fn a_session_that_is_not_read_still_closes() {
    let dir = Dir::new();
    let (session, events) = open(&dir, "turn").await;
    session.send(input("hi")).await.unwrap();
    session.close(CloseReason::UserRequest).await.unwrap();
    drop(events);
}

/// The stop that follows an unreadable stream is cut short by a shutdown, as any other stop.
#[tokio::test]
async fn a_shutdown_hurries_the_stop_of_a_flooded_stream() {
    let dir = Dir::new();
    let adapter = ClaudeAdapter::new(config(&dir));
    let session = adapter.open(&spec(&dir, "flood-stay")).await.unwrap();
    let mut events = session.events().unwrap();
    session.send(input("work")).await.unwrap();
    // The stream ends before the stop of its process.
    while events.recv().await.is_some() {}
    // The polite stages of a stop take far longer than this.
    let shut = tokio::time::timeout(Duration::from_secs(8), Adapter::shutdown(&adapter, Duration::from_millis(100)));
    shut.await.unwrap();
}

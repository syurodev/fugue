//! What a host relies on around the edges of a session: the owner of the processes during the
//! start, concurrent calls, restarted streams and handles that go away.

use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{Adapter, CloseReason, Decision, Session};

use super::session::{admitted, config, input, open, spec, until, written, Dir};
use crate::ClaudeAdapter;

#[tokio::test(start_paused = true)]
async fn the_host_knows_the_vendor_processes_before_the_handshake_ends() {
    let dir = Dir::new();
    let adapter = ClaudeAdapter::new(config(&dir));
    let (tell, told) = tokio::sync::oneshot::channel();
    let start = spec(&dir, "silent");
    let starting = tokio::spawn(async move {
        let spawning: fugue_vendor_contract::Spawning = Box::new(move || {
            Box::new(move |owner| {
                let _ = tell.send(owner);
            })
        });
        Adapter::start(&adapter, &start, spawning).await.map(drop)
    });
    let owner = told.await.unwrap();
    assert!(!starting.is_finished());
    assert!(owner.owns_pid(owner.identity().pid).unwrap());
    assert!(!owner.tree_empty().unwrap());
    assert_eq!(starting.await.unwrap().unwrap_err().code(), Code::DeadlineExceeded);
    assert!(owner.tree_empty().unwrap());
    // Nothing of it ran, so there is nothing to interrupt.
    assert_eq!(written(&dir, "req-stop-interrupt"), 0);
}

#[tokio::test]
async fn two_queued_interrupts_of_one_turn_both_get_their_answer() {
    let dir = Dir::new();
    let (session, _events) = open(&dir, "twice").await;
    let turn = session.send(input("work")).await.unwrap();
    let (first, second) = tokio::join!(session.interrupt_cancel_queued(&turn), session.interrupt_cancel_queued(&turn));
    first.unwrap();
    second.unwrap();
    session.close(CloseReason::UserRequest).await.unwrap();
}

#[tokio::test]
async fn a_restarted_stream_is_shown_from_its_start() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "restart").await;
    session.send(input("hi")).await.unwrap();
    let seen = until(&mut events, |o| o.turn_end.is_some()).await;
    let texts: Vec<&str> = seen.iter().filter_map(|o| o.partial.as_ref()).map(|p| p.text.as_str()).collect();
    assert_eq!(texts, ["first ", "second-TEXT"]);
    session.close(CloseReason::UserRequest).await.unwrap();
}

#[tokio::test]
async fn a_session_dropped_off_the_runtime_is_stopped() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "turn").await;
    let owner = session.peer_owner();
    std::thread::spawn(move || drop(session)).join().unwrap();
    // The events end with the CLI's output, which may be before its process is gone.
    let stopped = async {
        while events.recv().await.is_some() {}
        while !owner.tree_empty().unwrap() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(20), stopped).await.is_ok(), "the CLI was left running");
}

#[test]
fn close_returns_when_the_runtime_of_the_session_is_gone() {
    let dir = Dir::new();
    let runtime = || tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let first = runtime();
    let (session, _events) = first.block_on(open(&dir, "turn"));
    drop(first);
    let closed = runtime().block_on(async { tokio::time::timeout(Duration::from_secs(20), session.close(CloseReason::UserRequest)).await });
    assert_eq!(closed.unwrap().unwrap_err().code(), Code::Internal);
}

#[tokio::test]
async fn dropping_the_events_stops_the_session_so_that_no_request_waits_unseen() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "ask").await;
    session.send(input("clean up")).await.unwrap();
    let seen = until(&mut events, |o| o.server_request.is_some()).await;
    let request = seen.last().unwrap().server_request.clone().unwrap();
    drop(events);
    let refused = session.resolve(&request.request_id, Decision::default(), admitted()).await.unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition);
    session.close(CloseReason::UserRequest).await.unwrap();
    assert!(session.tree_empty().unwrap());
}

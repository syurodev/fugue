//! What is asked again right before a memory write is committed, and how many calls of one run
//! work at once.

use std::sync::mpsc;

use fugue_interaction::Ticket;
use fugue_memory::{EventSink, Limits, Workspaces};
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{ConnectionId, ErrorCode, ShutdownHandle};
use serde_json::{json, Value};

use super::session_fakes::{memory_with, Held, LocksOnWrite};
use super::session_memory::{add, text_of, Call, Rig};
use super::session_tools::{Served, PID};
use super::*;
use crate::services::sessiontools::{RunLimits, RUNNING, WAITING};
use crate::state::HostState;

/// A host that asks, whose memory is the test's own.
pub(super) async fn rig_with(workspaces: Arc<dyn Workspaces>, events: Arc<dyn EventSink>, limits: Limits) -> Rig {
    let host = Host::asking().await;
    let memory = memory_with(&host.data, workspaces, events, limits);
    let approvals = host.approvals.clone().unwrap();
    let served = Served::remembering(&host, HostState::for_test(ShutdownHandle::new().0), approvals, memory);
    Rig::over(host, served).await
}

/// A write whose file is read between the checks and the commit, where the store can be held.
fn anchored(label: &str) -> Value {
    let mut write = add(label);
    write["anchors"] = json!([{"root_name": "repo", "rel_path": "a"}]);
    write
}

fn limits_of(rig: &Rig) -> Arc<RunLimits> {
    let binding = rig.served.state.session_binding(ConnectionId(1)).unwrap();
    rig.host.service.tokens().limits(&binding).unwrap()
}

/// Polls `call` until its write is past its checks and held before the commit.
async fn held_back(call: &mut Call<'_>, held: &Held) {
    tokio::select! {
        answer = call.as_mut() => panic!("answered before the commit: {answer:?}"),
        () = held.entered.notified() => {}
    }
}

/// Waits for what the run of the session had going to end.
async fn all_done(limits: &RunLimits) {
    while limits.free() < RUNNING {
        tokio::task::yield_now().await;
    }
}

/// What happens between the checks of a write and its commit.
#[derive(Debug, Clone, Copy)]
enum Meanwhile {
    Plan,
    Ask,
    Revoked,
    Locked,
    Dropped,
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_is_committed_only_while_what_let_it_run_holds() {
    for meanwhile in [Meanwhile::Plan, Meanwhile::Ask, Meanwhile::Revoked, Meanwhile::Locked, Meanwhile::Dropped] {
        let held = Arc::new(Held::default());
        let rig = rig_with(Arc::clone(&held) as _, Arc::new(LocksOnWrite::default()), Limits::default()).await;
        held.arm();
        let arguments = anchored("late");
        // A new session is in `auto`: no card.
        let mut call = rig.write(&arguments);
        held_back(&mut call, &held).await;
        let limits = limits_of(&rig);
        match meanwhile {
            Meanwhile::Plan => rig.mode("plan").await,
            Meanwhile::Ask => rig.mode("ask").await,
            Meanwhile::Revoked => rig.host.service.tokens().revoke_session(&rig.session),
            Meanwhile::Locked => rig.host.data.vault.lock(),
            Meanwhile::Dropped => {}
        }
        if let Meanwhile::Dropped = meanwhile {
            drop(call);
            // The write still holds its place: the database works for it.
            assert_eq!(limits.free(), RUNNING - 1);
            held.release.notify_one();
        } else {
            held.release.notify_one();
            let answer = call.await;
            match meanwhile {
                Meanwhile::Plan => assert_eq!(text_of(&answer.unwrap()), ("refused by the session policy: plan_mode", true)),
                Meanwhile::Ask => assert_eq!(text_of(&answer.unwrap()), ("the approval of this write no longer holds", true)),
                Meanwhile::Revoked => assert_eq!(answer.unwrap_err().message(), "the session token is no longer valid"),
                _ => assert_eq!(answer.unwrap_err().code(), ErrorCode::FailedPrecondition),
            }
        }
        all_done(&limits).await;
        if let Meanwhile::Locked = meanwhile {
            rig.host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
        }
        assert!(rig.labels().await.is_empty(), "{meanwhile:?} wrote");
        rig.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_allow_and_a_grant_are_asked_again_at_the_commit() {
    let held = Arc::new(Held::default());
    let rig = rig_with(Arc::clone(&held) as _, Arc::new(LocksOnWrite::default()), Limits::default()).await;
    rig.mode("ask").await;
    // The mode turned to plan after the allow.
    held.arm();
    let arguments = anchored("allowed");
    let mut call = rig.write(&arguments);
    let ticket = rig.card(&mut call).await;
    rig.answer(&ticket, "allowed_once").await.unwrap();
    held_back(&mut call, &held).await;
    rig.mode("plan").await;
    held.release.notify_one();
    assert_eq!(text_of(&call.await.unwrap()), ("refused by the session policy: plan_mode", true));

    // The workspace's configuration changed under a write that runs on a grant.
    rig.mode("ask").await;
    assert!(!rig.asked(&add("first"), "allowed_session").await.is_error);
    held.arm();
    let arguments = anchored("granted");
    let mut call = rig.write(&arguments);
    held_back(&mut call, &held).await;
    rig.served.approvals.invalidate_workspace(&rig.host.data.workspace);
    held.release.notify_one();
    assert_eq!(text_of(&call.await.unwrap()), ("the approval of this write no longer holds", true));
    assert_eq!(rig.labels().await, ["first"]);

    // The mode is read again after the card: the tool of an allowed write does not even start.
    held.arm();
    let arguments = anchored("never started");
    let mut call = rig.write(&arguments);
    let ticket = rig.card(&mut call).await;
    rig.mode("plan").await;
    rig.answer(&ticket, "allowed_once").await.unwrap();
    tokio::select! {
        answer = call.as_mut() => assert_eq!(text_of(&answer.unwrap()), ("refused by the session policy: plan_mode", true)),
        () = held.entered.notified() => panic!("the write started"),
    }
    drop(call);
    rig.stop().await;
}

/// The configuration of the workspace of the rig is changed, as its service stores a change:
/// every change raises the revision of the configuration, one of a policy key that of the policy.
async fn reconfigure(rig: &Rig, policy: bool) {
    let id = rig.host.data.workspace.clone();
    let changed = move |conn: &mut fugue_storage::rusqlite::Connection| {
        let sql = "INSERT INTO workspaces (workspace_id, config_revision, policy_revision, config_hash, accepted_config_hash, \
                   missing_roots, created_at) VALUES (?1, 1, 1, '', '', '[]', 0) \
                   ON CONFLICT (workspace_id) DO UPDATE SET config_revision = config_revision + 1, \
                   policy_revision = policy_revision + ?2";
        conn.execute(sql, fugue_storage::rusqlite::params![id, i64::from(policy)])
            .map(drop)
            .map_err(|err| fugue_storage::db_error("reconfigure", err))
    };
    rig.host.data.store.call(changed).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_change_after_the_card_stops_the_allowed_write() {
    let held = Arc::new(Held::default());
    let rig = rig_with(Arc::clone(&held) as _, Arc::new(LocksOnWrite::default()), Limits::default()).await;
    rig.mode("ask").await;
    reconfigure(&rig, true).await;
    let gone = ("the approval of this write no longer holds", true);
    // While the card waits.
    let arguments = add("while asked");
    let mut call = rig.write(&arguments);
    let ticket = rig.card(&mut call).await;
    reconfigure(&rig, true).await;
    rig.answer(&ticket, "allowed_once").await.unwrap();
    assert_eq!(text_of(&call.await.unwrap()), gone);
    // Between the allow and the commit.
    held.arm();
    let arguments = anchored("allowed");
    let mut call = rig.write(&arguments);
    let ticket = rig.card(&mut call).await;
    rig.answer(&ticket, "allowed_once").await.unwrap();
    held_back(&mut call, &held).await;
    reconfigure(&rig, true).await;
    held.release.notify_one();
    assert_eq!(text_of(&call.await.unwrap()), gone);
    // With none, or one of a setting that is no policy, the write lands.
    assert!(!rig.asked(&add("unchanged"), "allowed_once").await.is_error);
    let arguments = add("renamed");
    let mut call = rig.write(&arguments);
    let ticket = rig.card(&mut call).await;
    reconfigure(&rig, false).await;
    rig.answer(&ticket, "allowed_once").await.unwrap();
    assert!(!call.await.unwrap().is_error);
    assert_eq!(rig.labels().await, ["renamed", "unchanged"]);
    rig.stop().await;
}

/// A policy that changes as the card is put up: the host read its revision before, so the grant the
/// user then gives is one of the old policy. It lets the next write neither run nor commit.
#[tokio::test(flavor = "multi_thread")]
async fn a_grant_is_one_of_the_policy_it_was_given_under() {
    let held = Arc::new(Held::default());
    let rig = rig_with(Arc::clone(&held) as _, Arc::new(LocksOnWrite::default()), Limits::default()).await;
    rig.mode("ask").await;
    reconfigure(&rig, true).await;
    let gone = ("the approval of this write no longer holds", true);
    let arguments = add("stale");
    let mut call = rig.write(&arguments);
    let ticket = rig.card(&mut call).await;
    // Stored, and the card not withdrawn: as when the change comes between the two.
    reconfigure(&rig, true).await;
    rig.answer(&ticket, "allowed_session").await.unwrap();
    assert_eq!(text_of(&call.await.unwrap()), gone);
    // The next write finds no grant and puts up a card of its own.
    assert!(!rig.asked(&add("granting"), "allowed_session").await.is_error);
    assert!(!rig.write(&add("granted")).await.unwrap().is_error);
    // A grant in force, and the policy changes between its lookup and the commit.
    held.arm();
    let arguments = anchored("overtaken");
    let mut call = rig.write(&arguments);
    held_back(&mut call, &held).await;
    reconfigure(&rig, true).await;
    held.release.notify_one();
    assert_eq!(text_of(&call.await.unwrap()), gone);
    assert_eq!(rig.labels().await, ["granted", "granting"]);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_committed_write_answers_success_whatever_follows() {
    let events = Arc::new(LocksOnWrite::default());
    let rig = rig_with(Arc::new(Held::default()), Arc::clone(&events) as _, Limits::default()).await;
    *events.0.lock().unwrap() = Some(rig.host.data.vault.clone());
    let answer = rig.write(&add("landed")).await.unwrap();
    assert!(!answer.is_error && answer.text.ends_with("revision=1 verified=false author=agent"), "{}", answer.text);
    assert_eq!(rig.host.data.vault.snapshot().state, fugue_vault::State::Locked);
    rig.host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    assert_eq!(rig.labels().await, ["landed"]);
    rig.stop().await;
}

fn read(rig: &Rig) -> Call<'_> {
    rig.call(1, "fugue_memory_overview", "")
}

/// Keeps the database busy until the first of these is sent to: nothing that reads it ends.
async fn busy(rig: &Rig) -> (mpsc::Sender<()>, tokio::task::JoinHandle<Result<(), fugue_platform::errcode::Error>>) {
    let (release, blocked) = mpsc::channel::<()>();
    let (entered, holds) = tokio::sync::oneshot::channel();
    let store = Arc::clone(&rig.host.data.store);
    let holding = tokio::spawn(async move {
        let wait = move |_: &mut fugue_storage::rusqlite::Connection| {
            let _ = entered.send(());
            let _ = blocked.recv();
            Ok(())
        };
        store.call(wait).await
    });
    holds.await.unwrap();
    (release, holding)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_has_two_calls_at_work_and_a_bounded_queue() {
    assert_eq!((RUNNING, WAITING), (2, 16));
    let rig = Rig::open().await;
    let limits = limits_of(&rig);
    let (release, holding) = busy(&rig).await;
    let mut calls: Vec<Call<'_>> = (0..RUNNING + WAITING).map(|_| read(&rig)).collect();
    for call in &mut calls {
        assert!(futures::poll!(call.as_mut()).is_pending());
    }
    assert_eq!((limits.free(), limits.queued()), (0, WAITING));
    let mut told = Box::pin(rig.served.tools.instructions(rig.served.connection(1, Some(PID))));
    let std::task::Poll::Ready(instructions) = futures::poll!(told.as_mut()) else { panic!("the instructions waited") };
    for refused in [read(&rig).await.unwrap_err(), instructions.unwrap_err()] {
        assert_eq!((refused.code(), refused.message()), (ErrorCode::Unavailable, "too many tool calls of this session are running"));
    }
    // Callers that give up free no place while the database still works for them.
    calls.drain(..RUNNING);
    assert_eq!(limits.free(), 0);
    // One that only waited gives its place in the queue back at once.
    calls.pop();
    assert_eq!(limits.queued(), WAITING - 1);
    release.send(()).unwrap();
    holding.await.unwrap().unwrap();
    for answer in futures::future::join_all(calls).await {
        assert!(!answer.unwrap().is_error);
    }
    all_done(&limits).await;
    assert_eq!(limits.queued(), 0);
    drop(told);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_the_user_allowed_waits_for_a_place_and_is_never_refused() {
    let rig = Rig::asking().await;
    let arguments = add("allowed");
    let mut write = rig.write(&arguments);
    let ticket = rig.card(&mut write).await;
    let limits = limits_of(&rig);
    all_done(&limits).await;
    let (release, holding) = busy(&rig).await;
    let mut reads: Vec<Call<'_>> = (0..RUNNING + WAITING).map(|_| read(&rig)).collect();
    for read in &mut reads {
        assert!(futures::poll!(read.as_mut()).is_pending());
    }
    assert_eq!((limits.free(), limits.queued()), (0, WAITING));
    rig.answer(&ticket, "allowed_once").await.unwrap();
    for _ in 0..3 {
        assert!(futures::poll!(write.as_mut()).is_pending(), "the allowed write did not wait");
        tokio::task::yield_now().await;
    }
    release.send(()).unwrap();
    holding.await.unwrap().unwrap();
    let (written, read) = tokio::join!(write, futures::future::join_all(reads));
    assert!(!written.unwrap().is_error && read.into_iter().all(|read| !read.unwrap().is_error));
    assert_eq!(rig.labels().await, ["allowed"]);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_waiting_for_its_card_holds_no_place() {
    let rig = Rig::asking().await;
    let arguments = add("waiting");
    let mut call = rig.write(&arguments);
    let _: Ticket = rig.card(&mut call).await;
    all_done(&limits_of(&rig)).await;
    let reads: [pb::CallToolResponse; 2] = [read(&rig).await.unwrap(), read(&rig).await.unwrap()];
    assert!(reads.iter().all(|read| !read.is_error));
    drop(call);
    rig.stop().await;
}

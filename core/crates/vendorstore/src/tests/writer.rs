//! The group-commit writer: what joins a batch, what fails alone and what is acknowledged.

use std::collections::BTreeMap;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use proptest::prelude::*;
use tokio::task::JoinHandle;

use super::*;
use crate::{refusal_of, Refusal};

/// Queues one append per request while the storage thread is held, so that they share a batch.
async fn batch(fixture: &Fixture, requests: Vec<(&str, i64, Event)>) -> Vec<Result<i64, Error>> {
    let held = fixture.hold_storage().await;
    let mut tasks: Vec<JoinHandle<_>> = Vec::new();
    for (session, expected, event) in requests {
        let (vendor, session) = (Arc::clone(&fixture.vendor), session.to_owned());
        tasks.push(tokio::spawn(async move { vendor.append(&session, expected, event).await }));
        // On the one thread of the runtime a yield lets the request reach the queue, in order.
        tokio::task::yield_now().await;
    }
    held.release().await;
    let mut outcomes = Vec::new();
    for task in tasks {
        outcomes.push(task.await.unwrap());
    }
    outcomes
}

fn refusals(outcomes: &[Result<i64, Error>]) -> Vec<Result<i64, Option<Refusal>>> {
    outcomes.iter().map(|outcome| outcome.as_ref().copied().map_err(refusal_of)).collect()
}

#[tokio::test]
async fn queued_appends_share_one_commit_and_a_lone_one_has_its_own() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    for id in ["a", "b", "c", "d"] {
        fixture.session(id).await;
    }
    let requests = ["a", "b", "c", "d"].map(|id| (id, 1, sealed(b"body"))).into();
    let outcomes = batch(&fixture, requests).await;
    assert_eq!(refusals(&outcomes), [Ok(2), Ok(2), Ok(2), Ok(2)]);
    assert_eq!(fixture.vendor.context.probe.commits(), 1);
    assert_eq!(fixture.vendor.append("a", 2, plain()).await.unwrap(), 3);
    assert_eq!(fixture.vendor.context.probe.commits(), 2);
    fixture.shutdown().await;
}

/// The budget of the concurrent case: four sessions that each have an append waiting when the
/// previous commit ends cost at most half a commit per event.
#[tokio::test]
async fn four_waiting_sessions_stay_within_half_a_commit_per_event() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    let ids = ["a", "b", "c", "d"];
    for id in ids {
        fixture.session(id).await;
    }
    let rounds = 10;
    for round in 1..=rounds {
        let outcomes = batch(&fixture, ids.map(|id| (id, round, plain())).into()).await;
        assert!(outcomes.iter().all(Result::is_ok));
    }
    let events = 4 * rounds as u64;
    assert!(2 * fixture.vendor.context.probe.commits() <= events);
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_failing_request_fails_alone() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    fixture.session("b").await;
    fixture.session("gone").await;
    fixture.vendor.purge_session("gone").await.unwrap();
    // The second event of this batch is refused after the first was written.
    let vendor = Arc::clone(&fixture.vendor);
    let held = fixture.hold_storage().await;
    let half = tokio::spawn(async move {
        let end = Event { turn_id: "none".into(), outcome: "completed".into(), ..Event::new("VendorTurnEnded") };
        vendor.append_batch("b", 1, vec![sealed(b"rolled back"), end]).await
    });
    tokio::task::yield_now().await;
    let vendor = Arc::clone(&fixture.vendor);
    let neighbours = tokio::spawn(async move {
        tokio::join!(
            vendor.append("a", 1, sealed(b"first")),
            vendor.append("a", 1, plain()),
            vendor.append("gone", 1, plain()),
            vendor.append("a", 2, plain()),
        )
    });
    tokio::task::yield_now().await;
    held.release().await;
    assert_eq!(refusal_of(&half.await.unwrap().unwrap_err()), Some(Refusal::TurnNotOpen));
    let (first, stale, purged, next) = neighbours.await.unwrap();
    assert_eq!(refusals(&[first, stale, purged, next]), [Ok(2), Err(Some(Refusal::SequenceConflict)), Err(Some(Refusal::Purged)), Ok(3)]);
    assert_eq!(fixture.column("SELECT session_id || sequence FROM vendor_events ORDER BY 1").await, ["a1", "a2", "a3", "b1"]);
    // Nothing of the rolled back request stayed: not its payload, not its key.
    assert_eq!(fixture.column("SELECT session_id FROM vendor_payloads").await, ["a"]);
    assert_eq!(fixture.column("SELECT session_id FROM vendor_session_keys").await, ["a"]);
    assert_eq!(fixture.vendor.context.probe.commits(), 1);
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_transaction_sqlite_rolls_back_acknowledges_nothing() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    fixture.session("b").await;
    fixture.session("c").await;
    assert!(
        fixture
            .execute(
                "CREATE TRIGGER test_abort BEFORE INSERT ON vendor_events WHEN NEW.session_id='b'
                 BEGIN SELECT RAISE(ROLLBACK,'test'); END",
            )
            .await
    );
    let outcomes = batch(&fixture, ["a", "b", "c"].map(|id| (id, 1, plain())).into()).await;
    assert!(outcomes.iter().all(|outcome| outcome.as_ref().is_err_and(|err| err.code() == Code::Unavailable)));
    assert_eq!(fixture.column("SELECT session_id || sequence FROM vendor_events ORDER BY 1").await, ["a1", "b1", "c1"]);
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_failed_commit_acknowledges_nothing_and_leaves_nothing() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    fixture.session("b").await;
    fixture.vendor.context.probe.set_hook(|| Err(Error::new(Code::Internal, "injected")));
    let outcomes = batch(&fixture, vec![("a", 1, sealed(b"x")), ("b", 1, plain()), ("b", 7, plain())]).await;
    assert_eq!(refusals(&outcomes), [Err(None), Err(None), Err(Some(Refusal::SequenceConflict))]);
    fixture.vendor.context.probe.clear_hook();
    assert_eq!(fixture.column("SELECT session_id || sequence FROM vendor_events ORDER BY 1").await, ["a1", "b1"]);
    assert_eq!(fixture.column("SELECT session_id FROM vendor_session_keys").await, Vec::<String>::new());
    assert_eq!(fixture.vendor.append("a", 1, sealed(b"x")).await.unwrap(), 2);
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_lock_before_the_commit_fails_the_protected_requests_only() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    for id in ["a", "b", "c"] {
        fixture.session(id).await;
    }
    let vault = fixture.vault.clone();
    fixture.vendor.context.probe.set_hook(move || {
        vault.lock();
        Ok(())
    });
    let requests = vec![("a", 1, sealed(b"secret")), ("b", 1, plain()), ("c", 1, sealed(b"other")), ("b", 2, plain())];
    let outcomes = batch(&fixture, requests).await;
    let locked = Err(Some(Refusal::VaultLocked));
    assert_eq!(refusals(&outcomes), [locked, Ok(2), locked, Ok(3)]);
    assert!(outcomes[0].as_ref().is_err_and(|err| err.code() == Code::Unavailable));
    assert_eq!(fixture.column("SELECT session_id || sequence FROM vendor_events ORDER BY 1").await, ["a1", "b1", "b2", "b3", "c1"]);
    assert_eq!(fixture.column("SELECT session_id FROM vendor_payloads").await, Vec::<String>::new());
    // Locked from the start: the same split, and metadata is still writable.
    let waiting = Event { state: "waiting".into(), waiting_reason: "vault_locked".into(), ..Event::new("QuotaObserved") };
    let outcomes = batch(&fixture, vec![("a", 1, sealed(b"secret")), ("c", 1, waiting)]).await;
    assert_eq!(refusals(&outcomes), [locked, Ok(2)]);
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_request_cancelled_before_it_joins_is_dropped() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    fixture.session("b").await;
    let held = fixture.hold_storage().await;
    let vendor = Arc::clone(&fixture.vendor);
    let kept = tokio::spawn(async move { vendor.append("b", 1, plain()).await });
    {
        let mut cancelled = std::pin::pin!(fixture.vendor.append("a", 1, plain()));
        // Polled once: the request is queued.
        assert!(tokio::time::timeout(Duration::ZERO, cancelled.as_mut()).await.is_err());
    }
    held.release().await;
    assert_eq!(kept.await.unwrap().unwrap(), 2);
    assert_eq!(fixture.column("SELECT session_id || sequence FROM vendor_events ORDER BY 1").await, ["a1", "b1", "b2"]);
    fixture.shutdown().await;
}

#[tokio::test]
async fn close_commits_what_is_queued_and_refuses_what_comes_later() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    let held = fixture.hold_storage().await;
    // More than the queue holds, so that some are still waiting for a place.
    let tasks: Vec<_> = (0..2 * crate::writer::QUEUE as i64)
        .map(|at| {
            let vendor = Arc::clone(&fixture.vendor);
            tokio::spawn(async move { vendor.append("a", at + 1, plain()).await })
        })
        .collect();
    tokio::task::yield_now().await;
    let vendor = Arc::clone(&fixture.vendor);
    let closing = tokio::spawn(async move { vendor.close(DEADLINE).await });
    tokio::task::yield_now().await;
    held.release().await;
    closing.await.unwrap().unwrap();
    let mut committed = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(_) => committed += 1,
            Err(err) => assert_eq!(err.code(), Code::Unavailable),
        }
    }
    // Every request that had a place was committed, the ones still waiting were refused.
    assert!(committed >= crate::writer::QUEUE);
    assert_eq!(fixture.column("SELECT CAST(COUNT(*) - 1 AS TEXT) FROM vendor_events").await, [committed.to_string()]);
    assert!(fixture.vendor.append("a", committed as i64 + 1, plain()).await.is_err());
    fixture.shutdown().await;
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, failure_persistence: None, ..ProptestConfig::default() })]

    /// Concurrent sessions keep contiguous sequences, and every acknowledged event is there after
    /// a reopen.
    #[test]
    fn acknowledged_events_are_contiguous_and_durable(
        plans in prop::collection::vec(prop::collection::vec((1usize..4, any::<bool>(), any::<bool>()), 1..8), 1..5),
    ) {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(3).enable_time().build().unwrap();
        runtime.block_on(async {
            let dir = TempDir::new();
            let first = fixture(&dir).await;
            for session in 0..plans.len() {
                first.session(&session.to_string()).await;
            }
            let tasks: Vec<_> = plans.iter().enumerate().map(|(session, plan)| {
                let (vendor, plan) = (Arc::clone(&first.vendor), plan.clone());
                tokio::spawn(async move {
                    let (id, mut last) = (session.to_string(), 1);
                    let mut acknowledged = BTreeMap::new();
                    for (events, protected, stale) in plan {
                        let body = |at: i64| format!("{session}-{at}").into_bytes();
                        let batch = (1..=events as i64).map(|at| match protected {
                            true => sealed(&body(last + at)),
                            false => plain(),
                        }).collect();
                        match vendor.append_batch(&id, if stale { last - 1 } else { last }, batch).await {
                            Ok(to) => {
                                assert!(!stale);
                                for at in last + 1..=to {
                                    acknowledged.insert(at, protected.then(|| Secret::new(body(at))));
                                }
                                last = to;
                            }
                            Err(err) => assert_eq!(refusal_of(&err), Some(Refusal::SequenceConflict)),
                        }
                    }
                    (id, last, acknowledged)
                })
            }).collect();
            let mut results = Vec::new();
            for task in tasks {
                results.push(task.await.unwrap());
            }
            first.shutdown().await;
            let again = fixture(&dir).await;
            for (id, last, acknowledged) in results {
                let events = again.vendor.events_since(&id, 1, 1000).await.unwrap();
                let sequences: Vec<i64> = events.iter().map(|event| event.sequence).collect();
                assert_eq!(sequences, (2..=last).collect::<Vec<_>>());
                assert_eq!(again.vendor.snapshot(&id).await.unwrap().last_sequence, last);
                for event in events {
                    match &acknowledged[&event.sequence] {
                        Some(body) => {
                            let stored = again.vendor.open_payload(&id, &event.payload_id).await.unwrap();
                            assert_eq!(stored.reveal(), body.reveal());
                        }
                        None => assert_eq!(event.payload_id, ""),
                    }
                }
            }
            again.shutdown().await;
        });
    }
}

/// Commits per event as they happen on this machine; run by hand:
/// `TMPDIR=<a directory on a real disk> cargo test -p fugue-vendorstore --release measure -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, not a check"]
async fn measure_commits_per_event() {
    const EVENTS: i64 = 200;
    for sessions in [1, 4] {
        let dir = TempDir::new();
        let fixture = fixture(&dir).await;
        for session in 0..sessions {
            fixture.session(&session.to_string()).await;
        }
        let started = std::time::Instant::now();
        let tasks: Vec<_> = (0..sessions)
            .map(|session| {
                let vendor = Arc::clone(&fixture.vendor);
                tokio::spawn(async move {
                    for at in 1..=EVENTS {
                        vendor.append(&session.to_string(), at, sealed(&[7; 512])).await.unwrap();
                    }
                })
            })
            .collect();
        for task in tasks {
            task.await.unwrap();
        }
        let (commits, events) = (fixture.vendor.context.probe.commits(), sessions * EVENTS);
        println!(
            "{sessions} session(s): {events} events, {commits} commits, {:.3} commits/event, {:?}",
            commits as f64 / events as f64,
            started.elapsed()
        );
        fixture.shutdown().await;
    }
}

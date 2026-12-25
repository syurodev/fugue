use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::Sequence;
use rusqlite::Connection;
use tokio::sync::oneshot;

use super::{clock, ids, TempDir};
use crate::{db_error, DirLock, Store};

const LONG: Duration = Duration::from_secs(30);

fn insert(conn: &mut Connection, id: &str) -> Result<(), Error> {
    let done = conn.execute("INSERT INTO vault_meta (id, data) VALUES (?1, x'00')", [id]);
    done.map(|_| ()).map_err(|err| db_error("insert", err))
}

fn count(conn: &mut Connection) -> Result<i64, Error> {
    conn.query_row("SELECT COUNT(*) FROM vault_meta", [], |row| row.get(0)).map_err(|err| db_error("count", err))
}

#[tokio::test]
async fn each_start_records_the_next_incarnation_and_data_stays() {
    let dir = TempDir::new();
    let (clock, ids) = (clock(), Sequence::new("host"));
    let first = Store::open(dir.path(), &clock, &ids).unwrap();
    assert_eq!(first.incarnation().lock_generation, 1);
    assert_eq!(first.incarnation().acquired_at, clock.now());
    assert_eq!(first.data_dir(), dir.path().canonicalize().unwrap());
    first.call(|conn| insert(conn, "kept")).await.unwrap();
    first.close(LONG).await.unwrap();

    clock.advance(Duration::from_secs(60));
    let second = Store::open(dir.path(), &clock, &ids).unwrap();
    assert_eq!(second.incarnation().lock_generation, 2);
    assert_ne!(second.incarnation().incarnation_id, first.incarnation().incarnation_id);
    assert_eq!(second.call(count).await.unwrap(), 1);
}

#[tokio::test]
async fn a_closed_store_refuses_calls_and_frees_the_directory() {
    let dir = TempDir::new();
    let store = Store::open(dir.path(), &clock(), &ids()).unwrap();
    assert!(DirLock::acquire(dir.path()).is_err());
    store.close(LONG).await.unwrap();
    store.close(LONG).await.unwrap();
    assert_eq!(store.call(count).await.unwrap_err().code(), Code::Unavailable);
    DirLock::acquire(dir.path()).unwrap();
}

#[tokio::test]
async fn a_panic_or_an_open_transaction_does_not_reach_the_next_call() {
    let dir = TempDir::new();
    let store = Store::open(dir.path(), &clock(), &ids()).unwrap();
    let err = store
        .call::<(), _>(|conn| {
            let tx = conn.transaction().unwrap();
            tx.execute("INSERT INTO vault_meta (id, data) VALUES ('panicked', x'00')", []).unwrap();
            std::panic::panic_any("panic-sentinel");
        })
        .await
        .unwrap_err();
    assert!(err.code() == Code::Internal && !err.to_string().contains("sentinel"), "{err}");
    store
        .call(|conn| {
            conn.execute_batch("BEGIN").map_err(|err| db_error("begin", err))?;
            insert(conn, "never committed")
        })
        .await
        .unwrap();
    assert_eq!(store.call(count).await.unwrap(), 0);
}

#[tokio::test]
async fn the_lock_is_held_until_the_running_and_queued_calls_have_ended() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(dir.path(), &clock(), &ids()).unwrap());
    let (started, running) = oneshot::channel();
    let (release, released) = mpsc::channel::<()>();
    let slow = tokio::spawn({
        let store = Arc::clone(&store);
        async move {
            store
                .call(move |conn| {
                    let _ = started.send(());
                    let _ = released.recv();
                    insert(conn, "slow")
                })
                .await
        }
    });
    running.await.unwrap();
    let queued = tokio::spawn({
        let store = Arc::clone(&store);
        async move { store.call(|conn| insert(conn, "queued")).await }
    });
    // Polled once, the second call is in the queue.
    tokio::task::yield_now().await;
    // The callers give up; the work does not.
    slow.abort();
    queued.abort();
    assert!(slow.await.is_err() && queued.await.is_err());

    assert_eq!(store.close(Duration::from_millis(50)).await.unwrap_err().code(), Code::DeadlineExceeded);
    assert!(DirLock::acquire(dir.path()).is_err(), "the lock was released under a running call");

    release.send(()).unwrap();
    store.close(LONG).await.unwrap();
    let again = Store::open(dir.path(), &clock(), &ids()).unwrap();
    assert_eq!(again.call(count).await.unwrap(), 2);
}

#[tokio::test]
async fn dropping_the_store_does_not_release_the_lock_under_a_running_call() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(dir.path(), &clock(), &ids()).unwrap());
    let (started, running) = oneshot::channel();
    let (release, released) = mpsc::channel::<()>();
    let (ended, end) = oneshot::channel::<()>();
    let caller = tokio::spawn({
        let store = Arc::clone(&store);
        async move {
            store
                .call(move |_| {
                    let _ended = ended;
                    let _ = started.send(());
                    let _ = released.recv();
                    Ok(())
                })
                .await
        }
    });
    running.await.unwrap();
    caller.abort();
    assert!(caller.await.is_err());
    drop(store);
    assert!(DirLock::acquire(dir.path()).is_err());
    release.send(()).unwrap();
    assert!(end.await.is_err());
}

#[tokio::test]
async fn a_connection_that_is_given_up_refuses_calls_and_keeps_the_lock() {
    for unusable in [|_: &mut Connection| false, |_: &mut Connection| -> bool { std::panic::panic_any("job") }] {
        let dir = TempDir::new();
        let store = Store::open(dir.path(), &clock(), &ids()).unwrap();
        store.submit(Box::new(unusable)).await.unwrap();
        for _ in 0..3 {
            assert_eq!(store.call(count).await.unwrap_err().code(), Code::Unavailable);
        }
        assert!(DirLock::acquire(dir.path()).is_err(), "the lock was released while the store lives");
        store.close(LONG).await.unwrap();
        DirLock::acquire(dir.path()).unwrap();
    }
}

#[tokio::test]
async fn a_call_waiting_for_a_place_does_not_hold_up_close() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(dir.path(), &clock(), &ids()).unwrap());
    let (release, released) = mpsc::channel::<()>();
    store
        .submit(Box::new(move |_| {
            let _ = released.recv();
            true
        }))
        .await
        .unwrap();
    for _ in 1..64 {
        store.submit(Box::new(|_| true)).await.unwrap();
    }
    let mut waiting = std::pin::pin!(store.call(count));
    // Polled once, then left alone.
    tokio::select! {
        biased;
        _ = &mut waiting => panic!("the queue is full"),
        () = std::future::ready(()) => {}
    }
    release.send(()).unwrap();
    store.close(LONG).await.unwrap();
    assert_eq!(waiting.await.unwrap_err().code(), Code::Unavailable);
}

#[tokio::test]
async fn a_blocking_call_works_on_a_runtime_thread_and_drops_what_never_started() {
    let dir = TempDir::new();
    let store = Store::open(dir.path(), &clock(), &ids()).unwrap();
    store.call_blocking(LONG, |conn| insert(conn, "blocking")).unwrap();

    let (release, released) = mpsc::channel::<()>();
    store
        .submit(Box::new(move |_| {
            let _ = released.recv();
            true
        }))
        .await
        .unwrap();
    let err = store.call_blocking(Duration::from_millis(20), |conn| insert(conn, "late")).unwrap_err();
    assert_eq!(err.code(), Code::DeadlineExceeded);
    release.send(()).unwrap();
    assert_eq!(store.call_blocking(LONG, count).unwrap(), 1);

    store.close(LONG).await.unwrap();
    assert_eq!(store.call_blocking(LONG, count).unwrap_err().code(), Code::Unavailable);
}

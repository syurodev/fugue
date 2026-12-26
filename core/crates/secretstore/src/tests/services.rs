use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Waker};
use std::time::Duration;

use fugue_platform::errcode::{expose, Code};

use super::{refused, start, value, Fixture};
use crate::service::MAX_WRITES;
use crate::{Caller, ChangesError, PutSecret, Scope, SecretService};

type Published = Arc<Mutex<Vec<(u64, &'static str, String)>>>;

fn service(f: &Fixture) -> (Arc<SecretService>, Published, Arc<AtomicUsize>) {
    let (published, mutations) = (Published::default(), Arc::new(AtomicUsize::new(0)));
    let (events, count, seen) = (Arc::clone(&published), Arc::clone(&mutations), Arc::clone(&published));
    let service = SecretService::new(
        f.secrets.clone(),
        move |seq, kind, payload| events.lock().unwrap().push((seq, kind, String::from_utf8(payload).unwrap())),
        move || {
            // Before the event of the same command.
            assert_eq!(seen.lock().unwrap().len(), count.fetch_add(1, Ordering::SeqCst));
            async {}
        },
    );
    (Arc::new(service), published, mutations)
}

fn service_without_order(f: &Fixture) -> (Arc<SecretService>, Published) {
    let published = Published::default();
    let events = Arc::clone(&published);
    let publish = move |seq, kind, payload| events.lock().unwrap().push((seq, kind, String::from_utf8(payload).unwrap()));
    (Arc::new(SecretService::new(f.secrets.clone(), publish, || async {})), published)
}

fn put(command: &str, secret: &str) -> PutSecret {
    PutSecret {
        command_id: command.to_owned(),
        scope: Scope::global(),
        name: "a<b".replace('<', "-"),
        description: "<d>".to_owned(),
        value: value(secret),
    }
}

#[tokio::test]
async fn only_the_app_reaches_the_secrets() {
    let f = Fixture::unlocked().await;
    let (service, published, _) = service(&f);
    for caller in [Caller::Local, Caller::Session] {
        let denied = (Code::PermissionDenied, "only the app client may access the secret store".to_owned());
        assert_eq!(refused(service.list(caller, None).await), denied);
        assert_eq!(refused(service.put(caller, put("c1", "0123456789")).await), denied);
        assert_eq!(refused(service.delete(caller, "c2".to_owned(), "s".to_owned()).await), denied);
    }
    assert!(f.secrets.list(None).await.unwrap().is_empty());
    assert!(published.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_replayed_command_answers_again_and_a_reused_id_is_refused() {
    let f = Fixture::unlocked().await;
    let (service, published, mutations) = service(&f);
    let first = service.put(Caller::App, put("c1", "0123456789")).await.unwrap();
    assert_eq!(service.put(Caller::App, put("c1", "0123456789")).await.unwrap(), first);
    let reused = "command_id was already used for a different secret command".to_owned();
    assert_eq!(refused(service.put(Caller::App, put("c1", "another-value")).await), (Code::InvalidArgument, reused.clone()));
    assert_eq!(refused(service.delete(Caller::App, "c1".to_owned(), first.secret_id.clone()).await).1, reused);
    assert!(service.delete(Caller::App, "c2".to_owned(), first.secret_id.clone()).await.unwrap());
    assert!(service.delete(Caller::App, "c2".to_owned(), first.secret_id.clone()).await.unwrap());
    assert_eq!(mutations.load(Ordering::SeqCst), 2);
    assert_eq!(refused(service.put(Caller::App, put("", "x")).await).1, "command_id is required");

    let events = published.lock().unwrap().clone();
    let row = format!(r#"{{"secret_id":"{}","scope_kind":"global","name":"a-b"}}"#, first.secret_id);
    assert_eq!(events, vec![(1, "secret_put", row.clone()), (2, "secret_deleted", row)]);
}

#[tokio::test]
async fn the_snapshot_holds_metadata_only_as_the_go_host_writes_it() {
    let f = Fixture::unlocked().await;
    let (service, _, _) = service(&f);
    service.put(Caller::App, put("c1", "0123456789")).await.unwrap();
    let snapshot = service.snapshot(Caller::Local).await.unwrap();
    let text = String::from_utf8(snapshot.payload().unwrap()).unwrap();
    assert_eq!(
        text,
        r#"{"secrets":[{"secret_id":"sec1","scope_kind":"global","name":"a-b","description":"\u003cd\u003e","created_at":"2026-11-02T10:00:00.5Z","updated_at":"2026-11-02T10:00:00.5Z"}]}"#
            .replace("sec1", &snapshot.secrets[0].secret_id)
    );
}

#[tokio::test]
async fn a_dropped_put_is_still_masked_and_announced() {
    let f = Fixture::unlocked().await;
    let (service, published, mutations) = service(&f);
    let mut events = Box::pin(service.put(Caller::App, put("c1", "0123456789")));
    // One poll starts the work, then the caller goes away.
    tokio::select! {
        biased;
        _ = &mut events => {}
        () = std::future::ready(()) => {}
    }
    drop(events);
    // The same command waits on nothing of the first; the store's thread is behind both.
    while published.lock().unwrap().is_empty() {
        tokio::task::yield_now().await;
    }
    assert_eq!(mutations.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_session_reads_nothing_of_the_topic() {
    let f = Fixture::unlocked().await;
    let (service, _, _) = service(&f);
    let denied = (Code::PermissionDenied, "a session may not read the secret store".to_owned());
    assert_eq!(refused(service.snapshot(Caller::Session).await), denied);
    let Err(ChangesError::Failed(err)) = service.changes_since(Caller::Session, 0).await else { panic!("a session read the changes") };
    assert_eq!(expose(&err), denied);
    for caller in [Caller::App, Caller::Local] {
        service.snapshot(caller).await.unwrap();
        service.changes_since(caller, 0).await.unwrap();
    }
}

#[tokio::test]
async fn writes_are_bounded_and_close_waits_for_them() {
    let f = Fixture::unlocked().await;
    let (service, published) = service_without_order(&f);
    let release = f.hold_storage().await;
    let mut puts: Vec<_> = (0..MAX_WRITES + 3).map(|i| Box::pin(service.put(Caller::App, put(&format!("c{i}"), "0123456789")))).collect();
    for one in &mut puts {
        assert!(!start(one.as_mut()).await);
    }
    assert_eq!(service.writing(), MAX_WRITES);
    // The callers go away: what started still runs, what waited does not.
    drop(puts);
    let mut close = Box::pin(service.close(Duration::from_secs(600)));
    assert!(!start(close.as_mut()).await);
    release.send(()).unwrap();
    close.await.unwrap();
    assert_eq!(published.lock().unwrap().len(), MAX_WRITES);
    let closed = (Code::Canceled, "the secret service is closed".to_owned());
    assert_eq!(refused(service.put(Caller::App, put("late", "0123456789")).await), closed);
}

/// A close that comes while a write is about to start waits for it.
#[tokio::test]
async fn close_waits_for_a_write_that_is_about_to_start() {
    let f = Fixture::unlocked().await;
    let (service, published) = service_without_order(&f);
    let waited = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&waited);
    *service.starting.lock().unwrap() = Some(Box::new(move |service| {
        let close = pin!(service.close(Duration::from_secs(600)));
        seen.store(close.poll(&mut Context::from_waker(Waker::noop())).is_pending(), Ordering::SeqCst);
    }));
    service.put(Caller::App, put("c1", "0123456789")).await.unwrap();
    assert!(waited.load(Ordering::SeqCst), "close ended before the write started");
    assert_eq!(published.lock().unwrap().len(), 1);
}

/// The redactor is rebuilt by `mutated`: neither the command nor a repeat of it may be answered
/// before that ends.
#[tokio::test]
async fn a_change_and_its_repeat_wait_for_the_masking() {
    let f = Fixture::unlocked().await;
    let (masked, entered) = (Arc::new(tokio::sync::Semaphore::new(0)), Arc::new(tokio::sync::Semaphore::new(0)));
    let (gate, inside) = (Arc::clone(&masked), Arc::clone(&entered));
    let service = Arc::new(SecretService::new(
        f.secrets.clone(),
        |_, _, _| {},
        move || {
            let (gate, inside) = (Arc::clone(&gate), Arc::clone(&inside));
            async move {
                inside.add_permits(1);
                gate.acquire().await.unwrap().forget();
            }
        },
    ));
    let mut first = Box::pin(service.put(Caller::App, put("c1", "0123456789")));
    assert!(!start(first.as_mut()).await);
    entered.acquire().await.unwrap().forget();
    let mut repeat = Box::pin(service.put(Caller::App, put("c1", "0123456789")));
    assert!(!start(first.as_mut()).await, "answered before the value was masked");
    assert!(!start(repeat.as_mut()).await, "a repeat was answered before the value was masked");
    masked.add_permits(2);
    assert_eq!(first.await.unwrap().secret_id, repeat.await.unwrap().secret_id);
}

/// Refused before it is hashed or takes a write slot: a closed service gives out none.
#[tokio::test]
async fn an_oversized_value_is_refused_before_a_write_slot() {
    let f = Fixture::unlocked().await;
    let (service, published) = service_without_order(&f);
    service.close(Duration::from_secs(600)).await.unwrap();
    let too_large = (Code::SecretsValueTooLarge, "secret value must be between 1 byte and 64 KiB".to_owned());
    assert_eq!(refused(service.put(Caller::App, put("c1", &"x".repeat(64 * 1024 + 1))).await), too_large);
    assert_eq!(refused(service.put(Caller::App, put("c2", &"x".repeat(64 * 1024))).await).0, Code::Canceled);
    assert!(published.lock().unwrap().is_empty());
}

/// A repeat that comes while the first is still masking runs nothing again, also after a later
/// command changed the same secret: the first value must not come back.
#[tokio::test]
async fn a_repeat_during_the_masking_gets_the_first_answer_and_writes_nothing() {
    let f = Fixture::unlocked().await;
    let (masked, entered) = (Arc::new(tokio::sync::Semaphore::new(0)), Arc::new(tokio::sync::Semaphore::new(0)));
    let (gate, inside) = (Arc::clone(&masked), Arc::clone(&entered));
    let published = Published::default();
    let events = Arc::clone(&published);
    let service = Arc::new(SecretService::new(
        f.secrets.clone(),
        move |seq, kind, payload| events.lock().unwrap().push((seq, kind, String::from_utf8(payload).unwrap())),
        move || {
            let (gate, inside) = (Arc::clone(&gate), Arc::clone(&inside));
            async move {
                inside.add_permits(1);
                gate.acquire().await.unwrap().forget();
            }
        },
    ));
    let mut first = Box::pin(service.put(Caller::App, put("c1", "old-value-1")));
    assert!(!start(first.as_mut()).await);
    entered.acquire().await.unwrap().forget();
    // The caller of the first goes away; the command stays claimed.
    drop(first);
    let mut repeat = Box::pin(service.put(Caller::App, put("c1", "old-value-1")));
    assert!(!start(repeat.as_mut()).await);
    assert_eq!(service.writing(), 1, "the repeat wrote again");
    let reused = "command_id was already used for a different secret command".to_owned();
    assert_eq!(refused(service.put(Caller::App, put("c1", "new-value-2")).await), (Code::InvalidArgument, reused));
    masked.add_permits(1);
    let meta = repeat.await.unwrap();
    assert_eq!(published.lock().unwrap().len(), 1, "the repeat wrote again");

    let delete = |command: &str| {
        let (service, id) = (Arc::clone(&service), meta.secret_id.clone());
        let command = command.to_owned();
        async move { service.delete(Caller::App, command, id).await }
    };
    let mut gone = Box::pin(delete("c2"));
    assert!(!start(gone.as_mut()).await);
    entered.acquire().await.unwrap().forget();
    let mut again = Box::pin(delete("c2"));
    assert!(!start(again.as_mut()).await);
    assert_eq!(service.writing(), 1, "the repeat ran the delete again");
    masked.add_permits(1);
    assert!(gone.await.unwrap());
    assert!(again.await.unwrap(), "the repeat of a delete ran it again");
    assert_eq!(published.lock().unwrap().len(), 2);
}

/// What waits on a command that fails gets its failure, and nothing of it is remembered.
#[tokio::test]
async fn a_repeat_of_a_command_that_fails_fails_with_it() {
    let f = Fixture::unlocked().await;
    let (service, published) = service_without_order(&f);
    let release = f.hold_storage().await;
    let mut first = Box::pin(service.delete(Caller::App, "c1".to_owned(), "nothing".to_owned()));
    let mut repeat = Box::pin(service.delete(Caller::App, "c1".to_owned(), "nothing".to_owned()));
    assert!(!start(first.as_mut()).await);
    assert!(!start(repeat.as_mut()).await);
    assert_eq!(service.writing(), 1);
    release.send(()).unwrap();
    let (first, repeat) = (refused(first.await), refused(repeat.await));
    assert_eq!(first.0, Code::StoreRecordNotFound);
    assert_eq!(first, repeat);
    // Run again, so it fails again rather than answering from memory.
    assert_eq!(refused(service.delete(Caller::App, "c1".to_owned(), "nothing".to_owned()).await), first);
    assert!(published.lock().unwrap().is_empty());
}

/// A first caller that goes away before its write began leaves the command to the next.
#[tokio::test]
async fn a_repeat_runs_a_command_whose_first_caller_left_before_the_write() {
    let f = Fixture::unlocked().await;
    let (service, published) = service_without_order(&f);
    let release = f.hold_storage().await;
    let mut held: Vec<_> = (0..MAX_WRITES).map(|i| Box::pin(service.put(Caller::App, put(&format!("h{i}"), "0123456789")))).collect();
    for one in &mut held {
        assert!(!start(one.as_mut()).await);
    }
    // Both wait: the first for a write slot, the repeat for the first.
    let mut first = Box::pin(service.put(Caller::App, put("c1", "0123456789")));
    let mut repeat = Box::pin(service.put(Caller::App, put("c1", "0123456789")));
    assert!(!start(first.as_mut()).await);
    assert!(!start(repeat.as_mut()).await);
    drop(first);
    release.send(()).unwrap();
    for one in held {
        one.await.unwrap();
    }
    repeat.await.unwrap();
    assert_eq!(published.lock().unwrap().len(), MAX_WRITES + 1);
}

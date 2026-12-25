use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use fugue_platform::errcode::Code;

use super::{refused, value, Fixture};
use crate::{Caller, PutSecret, Redactor, Scope, SecretService};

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
    let snapshot = service.snapshot().await.unwrap();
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
async fn the_redactor_masks_stored_values_until_the_vault_locks() {
    let f = Fixture::unlocked().await;
    f.put("api", "stored-value-42").await;
    let redactor = Redactor::new(f.secrets.clone());
    let text = "see stored-value-42 and one-time-value";
    assert_eq!(redactor.redact(text), text);
    redactor.rebuild().await.unwrap();
    redactor.add_ephemeral(value("one-time-value")).await.unwrap();
    let masked = redactor.redact(text);
    assert!(!masked.contains("stored-value-42") && !masked.contains("one-time-value"), "{masked}");

    let generation = redactor.generation();
    f.vault.lock();
    // Inside the lock call, with no rebuild.
    assert_eq!(redactor.redact(text), text);
    assert!(redactor.generation() > generation);
    redactor.rebuild().await.unwrap();
    redactor.add_ephemeral(value("one-time-value")).await.unwrap();
    assert_eq!(redactor.redact(text), text);
    f.unlock().await;
    redactor.rebuild().await.unwrap();
    let masked = redactor.redact(text);
    assert!(!masked.contains("stored-value-42") && masked.contains("one-time-value"), "{masked}");
}

#[tokio::test]
async fn the_redactor_task_rebuilds_at_each_unlock() {
    let f = Fixture::locked(true).await;
    let redactor = Arc::new(Redactor::new(f.secrets.clone()));
    let cancel = tokio_util::sync::CancellationToken::new();
    let task = {
        let (redactor, cancel) = (Arc::clone(&redactor), cancel.clone());
        tokio::spawn(async move { redactor.run(cancel, |_| {}).await })
    };
    f.unlock().await;
    f.put("api", "stored-value-42").await;
    f.vault.lock();
    let before = redactor.generation();
    f.unlock().await;
    while redactor.generation() == before {
        tokio::task::yield_now().await;
    }
    assert!(!redactor.redact("stored-value-42").contains("stored-value-42"));
    cancel.cancel();
    task.await.unwrap();
}

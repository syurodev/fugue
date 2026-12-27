//! A change commits only under the unlock it was accepted in.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::pin;

use super::guards::{password_of, stored, waits};
use super::{code, draft, draft_of, secret, unlock_elsewhere, Fixture, Spring, CANARY};
use crate::{Run, SaveInput, Secrets};

fn ran(f: &Fixture) -> Run<'static> {
    Run { sql: "SELECT 1", started_at: f.clock_now(), duration: Duration::ZERO, rows: 0, error_code: "", by_agent: false }
}

const CONNECTIONS: &str = "SELECT COUNT(*) FROM database_connections";
const ENTRIES: &str = "SELECT COUNT(*) FROM database_history";

#[tokio::test]
async fn a_change_that_waited_across_a_lock_is_refused() {
    let f = Fixture::new().await;
    let c = f.save(draft("shop"), CANARY).await.unwrap();
    let held = f.db.writes.lock().await;
    let create = f.save(draft("new"), CANARY);
    let mut moved = draft_of(&c);
    moved.settings.host = "other.example".to_owned();
    let update = f.db.save(SaveInput { draft: moved, ..SaveInput::default() });
    let duplicate = f.db.duplicate(c.id.clone(), String::new(), String::new());
    let delete = f.db.delete(c.id.clone(), String::new());
    pin!(create, update, duplicate, delete);
    assert!(waits(&f, create.as_mut()).await && waits(&f, update.as_mut()).await);
    assert!(waits(&f, duplicate.as_mut()).await && waits(&f, delete.as_mut()).await);
    f.vault.lock();
    f.unlock().await;
    let changes = f.host.changes.load(Ordering::SeqCst);
    drop(held);
    let (created, updated, copied, deleted) = tokio::join!(create, update, duplicate, delete);
    let refused = [code(created), code(updated), code(copied), code(deleted)];
    assert_eq!(refused, [Code::FailedPrecondition; 4]);
    // Nothing went to the secret store, not even for a moment.
    assert_eq!(f.host.changes.load(Ordering::SeqCst), changes);
    assert_eq!((f.number(CONNECTIONS).await, stored(&f).await), (1, 1));
    assert_eq!(password_of(&f, &c.id).await, Some(CANARY.into()));
}

#[tokio::test]
async fn a_lock_while_a_save_writes_its_secret_undoes_it() {
    let f = Fixture::new().await;
    *f.host.relock_at_change.lock().unwrap() = Some(f.vault.clone());
    assert_eq!(code(f.save(draft("shop"), CANARY).await), Code::FailedPrecondition);
    assert_eq!((f.number(CONNECTIONS).await, stored(&f).await), (0, 0));
    let c = f.save(draft("shop"), CANARY).await.unwrap();
    *f.host.relock_at_change.lock().unwrap() = Some(f.vault.clone());
    let replaced =
        f.db.save(SaveInput {
            draft: draft_of(&c),
            secrets: Secrets { password: secret("second"), ..Secrets::default() },
            ..SaveInput::default()
        })
        .await;
    assert_eq!(code(replaced), Code::FailedPrecondition);
    assert_eq!(stored(&f).await, 1);
    assert_eq!(password_of(&f, &c.id).await, Some(CANARY.into()));
}

#[tokio::test]
async fn a_lock_before_a_move_parts_nothing() {
    let f = Fixture::new().await;
    let c = f.save(draft("shop"), CANARY).await.unwrap();
    let mut moved = draft_of(&c);
    moved.settings.host = "other.example".to_owned();
    let vault = f.vault.clone();
    *f.trap.after_lock.lock().unwrap() = Some(Box::new(move || unlock_elsewhere(&vault)));
    // At the time of the update, before anything of it is written.
    f.trap.arm(Spring::Clock);
    let saved = f.db.save(SaveInput { draft: moved, ..SaveInput::default() }).await;
    assert_eq!(code(saved), Code::FailedPrecondition);
    assert_eq!(stored(&f).await, 1);
    assert_eq!(password_of(&f, &c.id).await, Some(CANARY.into()));
}

#[tokio::test]
async fn a_history_clear_or_entry_from_before_a_lock_is_not_written() {
    let f = Fixture::new().await;
    let c = f.save(draft("shop"), "").await.unwrap();
    f.db.record(&c, ran(&f)).await;
    // The database thread is busy, so the clear waits for it.
    let (release, blocked) = std::sync::mpsc::channel::<()>();
    let store = Arc::clone(&f.store);
    let busy = store.call(move |_| {
        blocked.recv().unwrap();
        Ok(())
    });
    let clear = f.db.clear_history(&c.id, "");
    pin!(busy, clear);
    tokio::select! {
        biased;
        _ = busy.as_mut() => panic!("the database thread waits"),
        _ = clear.as_mut() => panic!("the clear waits for the database thread"),
        () = std::future::ready(()) => {}
    }
    f.vault.lock();
    f.unlock().await;
    release.send(()).unwrap();
    let (waited, cleared) = tokio::join!(busy, clear);
    waited.unwrap();
    assert_eq!(code(cleared), Code::FailedPrecondition);
    assert_eq!(f.number(ENTRIES).await, 1);

    let vault = f.vault.clone();
    *f.trap.after_lock.lock().unwrap() = Some(Box::new(move || unlock_elsewhere(&vault)));
    // At the id of the entry.
    f.trap.arm(Spring::Id);
    f.db.record(&c, ran(&f)).await;
    assert_eq!(f.number(ENTRIES).await, 1);
    assert_eq!(*f.host.warnings.lock().unwrap(), [("record database history", Code::FailedPrecondition)]);
}

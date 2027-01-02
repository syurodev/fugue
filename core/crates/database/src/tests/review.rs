//! The guards the review of the connections asked for: without its guard, each test fails.

use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::Code;

use super::guards::{password_of, stored, waits, with_key};
use super::history::ran;
use super::{code, draft, draft_of, secret, Fixture, CANARY};
use crate::memory::{Memory, Pending, Slot};
use crate::purge::Purger;
use crate::{Connection, Draft, SaveInput, SaveMode, Secrets, MAX_SECRET_BYTES};

async fn key_of(f: &Fixture, id: &str) -> Option<Vec<u8>> {
    let (c, _) = f.db.load(id, "").await.unwrap();
    f.db.secret(&c, Slot::KeyPassword).await.unwrap().map(|value| value.to_vec())
}

async fn replace(f: &Fixture, c: &Connection, password: &str, key: &str) -> Result<Connection, fugue_platform::errcode::Error> {
    let secrets = Secrets { password: secret(password), key_password: secret(key) };
    f.db.save(SaveInput { draft: draft_of(c), secrets, ..SaveInput::default() }).await
}

#[tokio::test]
async fn a_replacement_that_fails_leaves_the_old_secrets() {
    let f = Fixture::new().await;
    let c = with_key(&f, "shop").await;
    // The lock comes after the first write: before the second secret, then before the record.
    for (password, key) in [("second-password", "second-key"), ("second-password", "")] {
        *f.host.lock_at_change.lock().unwrap() = Some(f.vault.clone());
        assert!(replace(&f, &c, password, key).await.is_err());
        f.unlock().await;
        assert_eq!(password_of(&f, &c.id).await.unwrap(), CANARY.as_bytes(), "{key}");
        assert_eq!(key_of(&f, &c.id).await.unwrap(), b"key-pw");
        f.db.sweep_secrets().await.unwrap();
        assert_eq!(stored(&f).await, 2);
    }
    // One that succeeds leaves no earlier value behind, however often.
    for password in ["third-password", "fourth-password", "fifth-password"] {
        replace(&f, &c, password, "").await.unwrap();
        assert_eq!(password_of(&f, &c.id).await.unwrap(), password.as_bytes());
        assert_eq!(key_of(&f, &c.id).await.unwrap(), b"key-pw");
        assert_eq!(stored(&f).await, 2);
    }
    // A new connection that locks half way leaves a sealed record for the sweep of the unlock.
    *f.host.lock_at_change.lock().unwrap() = Some(f.vault.clone());
    let mut d = draft("half");
    (d.settings.ssl_cert_path, d.settings.ssl_key_path) = ("/c.pem".to_owned(), "/k.pem".to_owned());
    let secrets = Secrets { password: secret(CANARY), key_password: secret("key-pw") };
    assert!(f.db.save(SaveInput { draft: d, secrets, ..SaveInput::default() }).await.is_err());
    f.unlock().await;
    f.db.sweep_secrets().await.unwrap();
    assert_eq!(stored(&f).await, 2);
}

#[tokio::test]
async fn one_save_gets_the_password_of_a_parsed_url() {
    let f = Fixture::new().await;
    let handle = f.db.parse_url(&format!("postgres://app:{CANARY}@db.example/shop")).await.unwrap().pending_id;
    let with = |name: &str| f.db.save(SaveInput { draft: draft(name), pending_id: handle.clone(), ..SaveInput::default() });
    // Both have looked at the handle before either may write.
    let held = f.db.writes.lock().await;
    let (mut first, mut second) = (pin!(with("one")), pin!(with("two")));
    assert!(waits(&f, first.as_mut()).await && waits(&f, second.as_mut()).await);
    drop(held);
    let (first, second) = tokio::join!(first, second);
    let (ok, err) = match (first, second) {
        (Ok(ok), Err(err)) | (Err(err), Ok(ok)) => (ok, err),
        other => panic!("expected one save to win and one to fail expired, got {other:?}"),
    };
    assert!(ok.has_password);
    assert_eq!(err.code(), Code::DatabasePasswordExpired);
}

#[tokio::test]
async fn a_close_waits_for_a_write_that_was_admitted() {
    let f = Fixture::new().await;
    let db = Arc::clone(&f.db);
    // A close that runs between the admission of the write and its start.
    *f.db.admitted.lock().unwrap() = Some(Box::new(move || {
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(pin!(db.close()).poll(&mut context), Poll::Pending);
    }));
    let c = f.save(draft("shop"), "").await.unwrap();
    f.db.close().await;
    f.db.record(&c, ran("SELECT 1", &f)).await;
    assert_eq!(f.number("SELECT COUNT(*) FROM database_history").await, 0);
    assert_eq!(*f.host.warnings.lock().unwrap(), [("record database history", Code::Unavailable)]);
}

#[tokio::test]
async fn a_lock_during_the_reading_of_history_refuses_it() {
    let f = Fixture::new().await;
    let c = f.save(draft("shop"), "").await.unwrap();
    for sql in ["SELECT 1", "SELECT 2"] {
        f.db.record(&c, ran(sql, &f)).await;
        f.clock.advance(Duration::from_millis(1));
    }
    // A damaged entry is told to the host after the last page, and the vault locks there.
    let oldest = "(SELECT MIN(history_id) FROM database_history)";
    f.run(format!("UPDATE database_history SET sealed_body = x'00' WHERE history_id = {oldest}")).await;
    *f.host.lock_at_warning.lock().unwrap() = Some(f.vault.clone());
    assert_eq!(code(f.db.list_history(&c.id, "", "", 0).await), Code::FailedPrecondition);
}

#[tokio::test]
async fn a_provide_from_before_a_lock_touches_nothing_newer() {
    let f = Fixture::new().await;
    let asks = Draft { save_mode: Some(SaveMode::Never), ..draft("asks") };
    let c = f.save(asks, "").await.unwrap();
    // The lock comes between the check and the keeping, and something newer is held by then.
    let (memory, vault) = (Arc::clone(&f.db.memory), f.vault.clone());
    *f.host.at_held.lock().unwrap() = Some(Box::new(move || {
        vault.lock();
        memory.keep("other", Slot::Password, secret("newer"));
    }));
    let secrets = Secrets { password: secret(CANARY), ..Secrets::default() };
    assert_eq!(code(f.db.provide_secret(&c.id, "", secrets, None).await), Code::FailedPrecondition);
    assert!(f.db.memory.has("other", Slot::Password));
    assert_eq!(f.db.memory.waiting(), 0);
}

#[tokio::test]
async fn what_is_held_in_memory_only_is_given_to_the_mask() {
    let f = Fixture::new().await;
    f.save(draft("stored"), CANARY).await.unwrap();
    let until = Draft { save_mode: Some(SaveMode::UntilRestart), ..draft("until") };
    f.save(until, "until-restart-password").await.unwrap();
    let asks = Draft { save_mode: Some(SaveMode::Never), ..draft("asks") };
    let c = f.save(asks, "").await.unwrap();
    // The password of a URL may wait for minutes before a save takes it.
    f.db.parse_url("postgres://app:parsed-password@db.example/shop").await.unwrap();
    let secrets = Secrets { password: secret("provided-password"), ..Secrets::default() };
    f.db.provide_secret(&c.id, "", secrets, None).await.unwrap();
    let held = ["until-restart-password", "parsed-password", "provided-password"].map(|value| value.as_bytes().to_vec());
    assert_eq!(*f.host.held.lock().unwrap(), held);
    // And every one of them is there to be given to it again.
    assert_eq!(f.db.held_secrets(2).len(), 2);
    let mut still: Vec<Vec<u8>> = f.db.held_secrets(192).iter().map(|value| value.reveal().clone()).collect();
    still.sort();
    let mut held = held.to_vec();
    held.sort();
    assert_eq!(still, held);
}

/// A clock that notes whether it was read under the lock of the held secrets.
struct Probe {
    memory: Arc<Memory>,
    reads: Mutex<Vec<bool>>,
}

impl Clock for Probe {
    fn now(&self) -> SystemTime {
        self.reads.lock().unwrap().push(self.memory.is_locked());
        SystemTime::UNIX_EPOCH
    }
}

/// A time read before the lock is older than what another call added meanwhile, which would then
/// count as expired.
#[test]
fn an_expiry_is_judged_by_a_time_read_under_the_lock() {
    let probe = Probe { memory: Arc::default(), reads: Mutex::default() };
    let c = crate::validate::normalize(&draft("shop")).unwrap();
    let pending = Pending { password: secret(CANARY), host: String::new(), port: 1, ssl_mode: None, ssl_ca_path: String::new() };
    probe.memory.provide("c", Slot::Password, secret(CANARY), &probe);
    let _ = probe.memory.take_provided("c", Slot::Password, &probe);
    probe.memory.keep_pending("h".to_owned(), pending, &probe);
    let _ = probe.memory.take_pending("unknown", &c, &probe);
    probe.memory.purge(&probe);
    assert_eq!(*probe.reads.lock().unwrap(), [true; 5]);
}

#[tokio::test]
async fn a_close_waits_for_a_password_that_is_being_handed_over() {
    for parsed in [true, false] {
        let f = Fixture::new().await;
        let c = f.save(Draft { save_mode: Some(SaveMode::Never), ..draft("asks") }, "").await.unwrap();
        // A close that runs while the mask is given the password.
        let db = Arc::clone(&f.db);
        *f.host.at_held.lock().unwrap() = Some(Box::new(move || {
            let mut context = Context::from_waker(Waker::noop());
            assert_eq!(pin!(db.close()).poll(&mut context), Poll::Pending);
        }));
        if parsed {
            let found = f.db.parse_url(&format!("postgres://app:{CANARY}@db.example/shop")).await.unwrap();
            assert!(found.password_present);
        } else {
            let secrets = Secrets { password: secret(CANARY), ..Secrets::default() };
            f.db.provide_secret(&c.id, "", secrets, None).await.unwrap();
        }
        assert_eq!(f.db.memory.waiting(), 1, "{parsed}");
        f.db.close().await;
        assert_eq!(f.db.memory.waiting(), 0);
    }
}

/// A clock that the test sets, back too.
struct Set(Mutex<SystemTime>);

impl Clock for Set {
    fn now(&self) -> SystemTime {
        *self.0.lock().unwrap()
    }
}

#[tokio::test(start_paused = true)]
async fn a_clock_moved_back_does_not_keep_an_expired_password() {
    let clock = Arc::new(Set(Mutex::new(SystemTime::UNIX_EPOCH + Duration::from_secs(7200))));
    let memory = Arc::new(Memory::default());
    memory.provide("c", Slot::Password, secret(CANARY), clock.as_ref());
    let watched: Arc<dyn Clock> = clock.clone();
    Purger::default().arm(&memory, &watched);
    // It waits for the two minutes of the password by now.
    tokio::time::sleep(Duration::from_millis(1)).await;
    assert_eq!(memory.waiting(), 1);
    *clock.0.lock().unwrap() -= Duration::from_secs(3600);
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(memory.waiting(), 0);
}

#[tokio::test]
async fn a_key_password_too_long_leaves_the_parsed_password_for_the_next_save() {
    let f = Fixture::new().await;
    let parsed = f.db.parse_url(&format!("postgres://app:{CANARY}@db.example/shop")).await.unwrap();
    let pending_id = parsed.pending_id;
    let secrets = Secrets { key_password: secret(&"p".repeat(MAX_SECRET_BYTES + 1)), ..Secrets::default() };
    let refused = f.db.save(SaveInput { draft: draft("new"), secrets, pending_id: pending_id.clone(), ..SaveInput::default() }).await;
    assert_eq!(code(refused), Code::DatabaseInvalidConnection);
    let saved = f.db.save(SaveInput { draft: draft("new"), pending_id, ..SaveInput::default() }).await.unwrap();
    assert_eq!(password_of(&f, &saved.id).await, Some(CANARY.into()));
}

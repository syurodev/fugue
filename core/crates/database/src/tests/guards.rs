//! One test for each guard of the secrets: without it, the test fails.

use std::future::Future;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_secretstore::Owner;

use super::history::ran;
use super::{code, draft, draft_of, secret, Fixture, Spring, CANARY};
use crate::memory::{Pending, Slot, PENDING_TTL, PROVIDED_TTL};
use crate::{Connection, Draft, Listed, Listing, SaveInput, SaveMode, Secrets, SslChoice, SslMode, MAX_SECRET_BYTES};

pub(super) async fn password_of(f: &Fixture, id: &str) -> Option<Vec<u8>> {
    let (c, _) = f.db.load(id, "").await.unwrap();
    f.db.secret(&c, Slot::Password).await.unwrap().map(|value| value.to_vec())
}

pub(super) async fn stored(f: &Fixture) -> i64 {
    f.number("SELECT COUNT(*) FROM secret_records").await
}

pub(super) async fn with_key(f: &Fixture, name: &str) -> Connection {
    let mut d = draft(name);
    (d.settings.ssl_cert_path, d.settings.ssl_key_path) = ("/c.pem".to_owned(), "/k.pem".to_owned());
    let secrets = Secrets { password: secret(CANARY), key_password: secret("key-pw") };
    f.db.save(SaveInput { draft: d, secrets, ..SaveInput::default() }).await.unwrap()
}

/// Database round trips, each of which lets whatever is ready take its next step.
async fn settle(f: &Fixture) {
    for _ in 0..50 {
        f.number("SELECT 1").await;
    }
}

/// Whether `work` is still not done after everything else had its turns.
pub(super) async fn waits<T>(f: &Fixture, work: std::pin::Pin<&mut impl Future<Output = T>>) -> bool {
    tokio::select! {
        biased;
        _ = work => false,
        () = settle(f) => true,
    }
}

#[tokio::test]
async fn a_password_does_not_follow_a_connection_elsewhere() {
    let changes: &[fn(&mut Draft)] = &[
        |d| d.settings.host = "other.example".to_owned(),
        |d| d.port = 6000,
        |d| d.settings.user = "other".to_owned(),
        |d| d.engine = Some(crate::Engine::MySql),
        |d| d.settings.ssh_config_id = "ssh-global".to_owned(),
        |d| d.settings.ssl_ca_path = "/other-ca.pem".to_owned(),
        |d| d.ssl_mode = SslChoice::Mode(SslMode::Disable),
    ];
    let f = Fixture::new().await;
    for (i, change) in changes.iter().enumerate() {
        for mode in [SaveMode::Forever, SaveMode::UntilRestart] {
            let first = Draft { save_mode: Some(mode), ..draft(&format!("c{i}-{}", mode == SaveMode::Forever)) };
            let c = f.save(first, CANARY).await.unwrap();
            let mut moved = draft_of(&c);
            change(&mut moved);
            let after = f.db.save(SaveInput { draft: moved, ..SaveInput::default() }).await.unwrap();
            assert!(!after.has_password, "change {i}");
            assert_eq!(password_of(&f, &c.id).await, None, "change {i}");
        }
    }
    // The client certificate and its key name the endpoint too.
    let files: &[fn(&mut Draft)] =
        &[|d| d.settings.ssl_cert_path = "/other-c.pem".to_owned(), |d| d.settings.ssl_key_path = "/other-k.pem".to_owned()];
    for (i, change) in files.iter().enumerate() {
        let c = with_key(&f, &format!("key{i}")).await;
        let mut moved = draft_of(&c);
        change(&mut moved);
        let after = f.db.save(SaveInput { draft: moved, ..SaveInput::default() }).await.unwrap();
        assert!(!after.has_password && !after.has_key_password, "file {i}");
    }
    assert_eq!(stored(&f).await, 0);
    // A stricter check and another label are the same place.
    let c = f.save(draft("same"), CANARY).await.unwrap();
    let mut same = draft_of(&c);
    (same.ssl_mode, same.settings.color) = (SslChoice::Mode(SslMode::VerifyFull), "#ff0000".to_owned());
    assert!(f.db.save(SaveInput { draft: same, ..SaveInput::default() }).await.unwrap().has_password);
}

#[tokio::test]
async fn a_failed_move_leaves_no_password_rather_than_a_wrong_pair() {
    let f = Fixture::new().await;
    let c = f.save(draft("shop"), CANARY).await.unwrap();
    // The first change of the record goes through, every later one fails.
    f.run(
        "CREATE TABLE changes (n INTEGER); INSERT INTO changes VALUES (0); \
           CREATE TRIGGER second_change BEFORE UPDATE ON database_connections BEGIN \
           SELECT RAISE(ABORT, 'no') FROM changes WHERE n > 0; UPDATE changes SET n = n + 1; END"
            .to_owned(),
    )
    .await;
    let mut moved = draft_of(&c);
    moved.settings.host = "other.example".to_owned();
    assert!(f.save(moved, "new-password").await.is_err());
    assert_eq!((password_of(&f, &c.id).await, stored(&f).await), (None, 0));
}

#[tokio::test]
async fn a_save_that_fails_leaves_no_secret_behind() {
    let f = Fixture::new().await;
    // The second secret cannot be stored.
    f.run(
        "CREATE TRIGGER one_secret BEFORE INSERT ON secret_records \
           WHEN (SELECT COUNT(*) FROM secret_records) > 0 BEGIN SELECT RAISE(ABORT, 'no'); END"
            .to_owned(),
    )
    .await;
    let mut d = draft("shop");
    (d.settings.ssl_cert_path, d.settings.ssl_key_path) = ("/c.pem".to_owned(), "/k.pem".to_owned());
    let secrets = Secrets { password: secret(CANARY), key_password: secret("key-pw") };
    assert!(f.db.save(SaveInput { draft: d, secrets, ..SaveInput::default() }).await.is_err());
    assert_eq!(stored(&f).await, 0);
    // Nor can the record.
    f.run(
        "DROP TRIGGER one_secret; CREATE TRIGGER no_record BEFORE INSERT ON database_connections \
           BEGIN SELECT RAISE(ABORT, 'no'); END"
            .to_owned(),
    )
    .await;
    assert!(f.save(draft("shop"), CANARY).await.is_err());
    assert_eq!(stored(&f).await, 0);
}

#[tokio::test]
async fn an_unlock_sweeps_the_secrets_no_connection_names() {
    let f = Fixture::new().await;
    let c = with_key(&f, "shop").await;
    let scope = fugue_secretstore::Scope { kind: "global".to_owned(), id: String::new() };
    f.secrets.put_owned(Owner::Database, scope, "database.gone.password", "", secret("left over")).await.unwrap();
    assert_eq!(stored(&f).await, 3);
    f.db.sweep_secrets().await.unwrap();
    assert_eq!((stored(&f).await, password_of(&f, &c.id).await), (2, Some(CANARY.into())));
    f.vault.lock();
    assert_eq!(code(f.db.sweep_secrets().await), Code::FailedPrecondition);
}

#[tokio::test]
async fn a_damaged_record_is_listed_by_name_and_can_be_deleted() {
    let f = Fixture::new().await;
    let bad = f.save(draft("bad"), CANARY).await.unwrap();
    f.save(draft("good"), CANARY).await.unwrap();
    f.run(format!("UPDATE database_connections SET sealed_body = x'00' WHERE connection_id = '{}'", bad.id)).await;
    let Listing::Full(all) = f.db.list("").await.unwrap() else { panic!("the vault is open") };
    let names: Vec<(bool, String)> = all
        .iter()
        .map(|entry| match entry {
            Listed::Open(c) => (true, c.settings.name.clone()),
            Listed::Damaged(s) => (false, s.name.clone()),
        })
        .collect();
    assert_eq!(names, [(false, "bad".to_owned()), (true, "good".to_owned())]);
    // A damaged record keeps its secret until it goes.
    f.db.sweep_secrets().await.unwrap();
    assert_eq!(stored(&f).await, 2);
    f.db.delete(bad.id, String::new()).await.unwrap();
    assert_eq!((stored(&f).await, f.number("SELECT COUNT(*) FROM database_connections").await), (1, 1));
}

#[tokio::test]
async fn a_lock_between_the_check_and_the_keeping_keeps_nothing() {
    let f = Fixture::new().await;
    // At the id of the pending password.
    f.trap.arm(Spring::Id);
    let url = format!("postgres://app:{CANARY}@db.example/shop");
    assert_eq!(code(f.db.parse_url(&url).await), Code::FailedPrecondition);
    assert_eq!(f.db.memory.waiting(), 0);
    f.unlock().await;
    // Where the provided one goes to the mask.
    let asked = f.save(Draft { save_mode: Some(SaveMode::Never), ..draft("asked") }, "").await.unwrap();
    let vault = f.vault.clone();
    *f.host.at_held.lock().unwrap() = Some(Box::new(move || vault.lock()));
    let provided = f.db.provide_secret(&asked.id, "", Secrets { password: secret(CANARY), ..Secrets::default() }, None).await;
    assert_eq!((code(provided), f.db.memory.waiting()), (Code::FailedPrecondition, 0));
    f.unlock().await;
    // Between the two secrets a save keeps: the first stored one has just been deleted.
    let c = with_key(&f, "kept").await;
    *f.host.lock_at_change.lock().unwrap() = Some(f.vault.clone());
    let secrets = Secrets { password: secret(CANARY), key_password: secret("key-pw") };
    let d = Draft { save_mode: Some(SaveMode::UntilRestart), ..draft_of(&c) };
    f.db.save(SaveInput { draft: d, secrets, ..SaveInput::default() }).await.unwrap();
    assert!(!f.db.memory.has(&c.id, Slot::Password) && !f.db.memory.has(&c.id, Slot::KeyPassword));
}

#[tokio::test]
async fn what_was_provided_goes_with_a_save_and_with_the_connection() {
    let f = Fixture::new().await;
    let c = f.save(Draft { save_mode: Some(SaveMode::Never), ..draft("asked") }, "").await.unwrap();
    let provide = || f.db.provide_secret(&c.id, "", Secrets { password: secret(CANARY), ..Secrets::default() }, None);
    provide().await.unwrap();
    f.db.save(SaveInput { draft: draft_of(&c), ..SaveInput::default() }).await.unwrap();
    assert_eq!(f.db.memory.waiting(), 0);
    provide().await.unwrap();
    f.db.delete(c.id.clone(), String::new()).await.unwrap();
    assert_eq!(f.db.memory.waiting(), 0);
}

#[tokio::test]
async fn changes_wait_for_each_other_and_run_to_their_end() {
    let f = Fixture::new().await;
    let asked = f.save(Draft { save_mode: Some(SaveMode::Never), ..draft("asked") }, "").await.unwrap();
    let held = f.db.writes.lock().await;
    let provide = f.db.provide_secret(&asked.id, "", Secrets { password: secret(CANARY), ..Secrets::default() }, None);
    tokio::pin!(provide);
    assert!(waits(&f, provide.as_mut()).await);
    // A save that its caller drops half way still ends, and close waits for it.
    {
        let save = f.save(draft("dropped"), CANARY);
        tokio::pin!(save);
        assert!(waits(&f, save.as_mut()).await);
    }
    assert_eq!(f.number("SELECT COUNT(*) FROM database_connections").await, 1);
    let close = f.db.close();
    tokio::pin!(close);
    assert!(waits(&f, close.as_mut()).await);
    drop(held);
    // The first in line for the lock has to go on, or the ones behind it wait for good.
    let (provided, ()) = tokio::join!(provide, close);
    provided.unwrap();
    assert_eq!(f.number("SELECT COUNT(*) FROM database_connections").await, 2);
}

#[tokio::test(start_paused = true)]
async fn a_secret_that_waited_too_long_is_dropped_without_a_call() {
    let f = Fixture::new().await;
    let c = f.save(Draft { save_mode: Some(SaveMode::Never), ..draft("asked") }, "").await.unwrap();
    f.db.parse_url(&format!("postgres://app:{CANARY}@db.example/shop")).await.unwrap();
    f.db.provide_secret(&c.id, "", Secrets { password: secret(CANARY), ..Secrets::default() }, None).await.unwrap();
    for (age, left) in [(PROVIDED_TTL, 1), (PENDING_TTL - PROVIDED_TTL, 0)] {
        f.clock.advance(age + Duration::from_millis(1));
        tokio::time::sleep(age + Duration::from_secs(1)).await;
        assert_eq!(f.db.memory.waiting(), left);
    }
}

#[tokio::test]
async fn a_record_loaded_before_a_move_gets_no_password_of_the_new_endpoint() {
    let f = Fixture::new().await;
    // The old secret cannot be deleted, so the store rewrites its row under the same id.
    f.run("CREATE TRIGGER keep_secrets BEFORE DELETE ON secret_records BEGIN SELECT RAISE(ABORT, 'no'); END".to_owned()).await;
    for (name, mode) in [("forever", SaveMode::Forever), ("restart", SaveMode::UntilRestart), ("never", SaveMode::Never)] {
        let never = mode == SaveMode::Never;
        let first = Draft { save_mode: Some(mode), ..draft(name) };
        let c = f.save(first, if never { "" } else { CANARY }).await.unwrap();
        let loaded = f.db.load(&c.id, "").await.unwrap().0;
        let mut moved = draft_of(&c);
        moved.settings.host = "b.example".to_owned();
        f.save(moved, if never { "" } else { "second" }).await.unwrap();
        if never {
            f.db.provide_secret(&c.id, "", Secrets { password: secret("second"), ..Secrets::default() }, None).await.unwrap();
        }
        assert_eq!(code(f.db.secret(&loaded, Slot::Password).await), Code::FailedPrecondition, "{name}");
        assert_eq!(password_of(&f, &c.id).await, Some(b"second".to_vec()), "{name}");
    }
}

#[tokio::test]
async fn a_refused_update_leaves_the_record_and_its_password_as_they_were() {
    let f = Fixture::new().await;
    let c = f.save(draft("shop"), CANARY).await.unwrap();
    let asked = f.save(Draft { save_mode: Some(SaveMode::Never), ..draft("asked") }, "").await.unwrap();
    f.db.provide_secret(&asked.id, "", Secrets { password: secret(CANARY), ..Secrets::default() }, None).await.unwrap();
    let long = "p".repeat(MAX_SECRET_BYTES + 1);
    let refused = [
        (Secrets { password: secret(&long), ..Secrets::default() }, false),
        (Secrets { password: secret("x"), ..Secrets::default() }, true),
        (Secrets { key_password: secret("x"), ..Secrets::default() }, false),
    ];
    for (secrets, clear_password) in refused {
        let mut moved = draft_of(&c);
        moved.settings.host = "other.example".to_owned();
        let result = f.db.save(SaveInput { draft: moved, secrets, clear_password, ..SaveInput::default() }).await;
        assert_eq!(code(result), Code::DatabaseInvalidConnection);
        assert_eq!(f.db.get(&c.id, "").await.unwrap().settings.host, "db.example");
        assert_eq!(password_of(&f, &c.id).await, Some(CANARY.into()));
    }
    let mut moved = draft_of(&asked);
    moved.settings.host = "other.example".to_owned();
    let secrets = Secrets { password: secret(&long), ..Secrets::default() };
    assert!(f.db.save(SaveInput { draft: moved, secrets, ..SaveInput::default() }).await.is_err());
    assert_eq!(f.db.memory.waiting(), 1);
}

#[tokio::test]
async fn sweep_delete_duplicate_and_the_read_of_a_secret_wait_their_turn() {
    let f = Fixture::new().await;
    let c = f.save(draft("shop"), CANARY).await.unwrap();
    let other = f.save(draft("other"), CANARY).await.unwrap();
    let held = f.db.writes.lock().await;
    let sweep = f.db.sweep_secrets();
    tokio::pin!(sweep);
    assert!(waits(&f, sweep.as_mut()).await);
    let duplicate = f.db.duplicate(c.id.clone(), String::new(), String::new());
    tokio::pin!(duplicate);
    assert!(waits(&f, duplicate.as_mut()).await);
    let delete = f.db.delete(other.id.clone(), String::new());
    tokio::pin!(delete);
    assert!(waits(&f, delete.as_mut()).await);
    let read = f.db.secret(&c, Slot::Password);
    tokio::pin!(read);
    assert!(waits(&f, read.as_mut()).await);
    drop(held);
    let (swept, copied, deleted, value) = tokio::join!(sweep, duplicate, delete, read);
    swept.unwrap();
    copied.unwrap();
    deleted.unwrap();
    assert!(value.unwrap().is_some());
}

#[tokio::test]
async fn a_closed_service_takes_no_write_and_no_new_secret() {
    let f = Fixture::new().await;
    let kept = f.save(Draft { save_mode: Some(SaveMode::UntilRestart), ..draft("kept") }, CANARY).await.unwrap();
    let asked = f.save(Draft { save_mode: Some(SaveMode::Never), ..draft("asked") }, "").await.unwrap();
    f.db.record(&kept, ran("SELECT 1", &f)).await;
    f.db.close().await;
    assert_eq!(code(f.db.clear_history(&kept.id, "").await), Code::Unavailable);
    assert_eq!(f.number("SELECT COUNT(*) FROM database_history").await, 1);
    assert!(!f.db.memory.has(&kept.id, Slot::Password));
    let provided = f.db.provide_secret(&asked.id, "", Secrets { password: secret(CANARY), ..Secrets::default() }, None).await;
    assert_eq!(code(provided), Code::Unavailable);
    assert_eq!(code(f.db.parse_url(&format!("postgres://app:{CANARY}@db.example/shop")).await), Code::Unavailable);
    let again = Draft { save_mode: Some(SaveMode::UntilRestart), ..draft("late") };
    assert_eq!(code(f.save(again, CANARY).await), Code::Unavailable);
    // Nor is what a call that was under way hands over held.
    f.db.memory.keep(&kept.id, Slot::Password, secret(CANARY));
    f.db.memory.provide(&asked.id, Slot::Password, secret(CANARY), f.clock.as_ref());
    let (host, ssl_ca_path) = ("db.example".to_owned(), String::new());
    let pending = Pending { password: secret(CANARY), host, port: 5432, ssl_mode: None, ssl_ca_path };
    f.db.memory.keep_pending("late".to_owned(), pending, f.clock.as_ref());
    assert!(!f.db.memory.has(&kept.id, Slot::Password));
    assert_eq!(f.db.memory.waiting(), 0);
}

#[tokio::test]
async fn a_history_failure_is_reported_when_the_caller_is_gone() {
    let f = Fixture::new().await;
    f.run("CREATE TRIGGER no_history BEFORE INSERT ON database_history BEGIN SELECT RAISE(ABORT, 'no'); END".to_owned()).await;
    let c = f.save(draft("shop"), "").await.unwrap();
    {
        let run = crate::Run {
            sql: "SELECT 1",
            started_at: f.clock_now(),
            duration: Duration::ZERO,
            rows: 0,
            error_code: "",
            by_agent: false,
            session_id: "",
        };
        let record = f.db.record(&c, run);
        tokio::pin!(record);
        // One poll starts the write; then the caller leaves.
        tokio::select! {
            biased;
            () = record.as_mut() => panic!("the entry is written elsewhere"),
            () = std::future::ready(()) => {}
        }
    }
    f.db.close().await;
    let warnings = f.host.warnings.lock().unwrap();
    assert_eq!(warnings.iter().map(|(what, _)| *what).collect::<Vec<_>>(), ["record database history"]);
}

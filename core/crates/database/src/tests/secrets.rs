//! Where each save mode keeps a secret, and what drops it.

use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_secretstore::Owner;

use super::{code, draft, draft_of, secret, Fixture, CANARY};
use crate::memory::{Slot, MAX_PENDING, MAX_PROVIDED, PENDING_TTL, PROVIDED_TTL};
use crate::{Auth, Connection, Draft, SaveInput, SaveMode, Secrets, SslChoice, SslMode, MAX_SECRET_BYTES};

fn url() -> String {
    format!("postgres://app:{CANARY}@db.example/shop")
}

/// What a connection would be given.
async fn password_of(f: &Fixture, id: &str) -> Option<Vec<u8>> {
    let (c, _) = f.db.load(id, "").await.unwrap();
    f.db.secret(&c, Slot::Password).await.unwrap().map(|value| value.to_vec())
}

async fn stored(f: &Fixture) -> i64 {
    f.number("SELECT COUNT(*) FROM secret_records").await
}

fn moved(c: &Connection, mode: SaveMode) -> Draft {
    Draft { save_mode: Some(mode), ..draft_of(c) }
}

async fn update(f: &Fixture, d: Draft) -> Connection {
    f.db.save(SaveInput { draft: d, ..SaveInput::default() }).await.unwrap()
}

#[tokio::test]
async fn each_save_mode_keeps_the_password_in_its_place() {
    let f = Fixture::new().await;
    let c = f.save(draft("shop"), CANARY).await.unwrap();
    assert_eq!((stored(&f).await, password_of(&f, &c.id).await), (1, Some(CANARY.into())));
    let reference = f.db.load(&c.id, "").await.unwrap().1.password_ref;
    assert_eq!(f.secrets.open(Owner::Database, &reference).await.unwrap().reveal(), CANARY.as_bytes());

    // Nothing given: the stored one stays.
    assert!(update(&f, draft_of(&c)).await.has_password);
    assert_eq!(password_of(&f, &c.id).await, Some(CANARY.into()));
    // A new one replaces it in place.
    f.save(draft_of(&c), "second").await.unwrap();
    assert_eq!((stored(&f).await, password_of(&f, &c.id).await), (1, Some("second".into())));

    // UNTIL_RESTART: the stored one is deleted, and only a new one is kept in memory.
    let kept = update(&f, moved(&c, SaveMode::UntilRestart)).await;
    assert_eq!((stored(&f).await, kept.has_password), (0, false));
    let kept = f.save(moved(&c, SaveMode::UntilRestart), CANARY).await.unwrap();
    assert_eq!((stored(&f).await, kept.has_password, password_of(&f, &c.id).await), (0, true, Some(CANARY.into())));
    assert!(update(&f, draft_of(&kept)).await.has_password);

    // NEVER: nothing is kept.
    let never = f.save(moved(&c, SaveMode::Never), CANARY).await.unwrap();
    assert_eq!((stored(&f).await, never.has_password, password_of(&f, &c.id).await), (0, false, None));
    assert!(!update(&f, moved(&c, SaveMode::UntilRestart)).await.has_password);
    assert!(f.host.changes.load(std::sync::atomic::Ordering::SeqCst) >= 3);
    assert!(f.host.warnings.lock().unwrap().is_empty());
}

#[tokio::test]
async fn clear_auth_none_and_a_missing_key_path_drop_secrets() {
    let f = Fixture::new().await;
    let mut d = draft("shop");
    (d.settings.ssl_cert_path, d.settings.ssl_key_path) = ("/c.pem".to_owned(), "/k.pem".to_owned());
    let secrets = Secrets { password: secret(CANARY), key_password: secret("key-pw") };
    let c = f.db.save(SaveInput { draft: d, secrets, ..SaveInput::default() }).await.unwrap();
    assert_eq!((c.has_password, c.has_key_password, stored(&f).await), (true, true, 2));

    let cleared = f.db.save(SaveInput { draft: draft_of(&c), clear_password: true, ..SaveInput::default() }).await.unwrap();
    assert_eq!((cleared.has_password, cleared.has_key_password, stored(&f).await), (false, true, 1));
    let mut no_key = draft_of(&c);
    (no_key.settings.ssl_cert_path, no_key.settings.ssl_key_path) = (String::new(), String::new());
    assert_eq!((update(&f, no_key).await.has_key_password, stored(&f).await), (false, 0));

    let c = f.save(draft_of(&c), CANARY).await.unwrap();
    let none = update(&f, Draft { auth: Some(Auth::None), ..draft_of(&c) }).await;
    assert_eq!((none.has_password, stored(&f).await), (false, 0));
}

#[tokio::test]
async fn a_secret_that_cannot_be_meant_is_refused_and_nothing_is_written() {
    let f = Fixture::new().await;
    let refused = Code::DatabaseInvalidConnection;
    let too_long = "p".repeat(MAX_SECRET_BYTES + 1);
    assert_eq!(code(f.save(draft("a"), &too_long).await), refused);
    assert_eq!(code(f.save(Draft { auth: Some(Auth::None), ..draft("a") }, CANARY).await), refused);
    let both = SaveInput {
        draft: draft("a"),
        secrets: Secrets { password: secret(CANARY), ..Secrets::default() },
        clear_password: true,
        ..SaveInput::default()
    };
    assert_eq!(code(f.db.save(both).await), refused);
    let key_without_path =
        SaveInput { draft: draft("a"), secrets: Secrets { key_password: secret("k"), ..Secrets::default() }, ..SaveInput::default() };
    assert_eq!(code(f.db.save(key_without_path).await), refused);
    assert_eq!((stored(&f).await, f.number("SELECT COUNT(*) FROM database_connections").await), (0, 0));
}

#[tokio::test]
async fn a_lock_drops_what_is_held_in_memory() {
    let f = Fixture::new().await;
    let kept = f.save(Draft { save_mode: Some(SaveMode::UntilRestart), ..draft("kept") }, CANARY).await.unwrap();
    let asked = f.save(Draft { save_mode: Some(SaveMode::Never), ..draft("asked") }, "").await.unwrap();
    f.db.provide_secret(&asked.id, "", Secrets { password: secret(CANARY), ..Secrets::default() }, None).await.unwrap();
    let pending = f.db.parse_url(&url()).await.unwrap().pending_id;
    f.vault.lock();
    assert_eq!(code(f.db.parse_url(&url()).await), Code::FailedPrecondition);
    // A URL without a password holds no secret.
    assert!(f.db.parse_url("postgres://app@db.example/shop").await.is_ok());
    f.unlock().await;
    assert_eq!((password_of(&f, &kept.id).await, password_of(&f, &asked.id).await), (None, None));
    assert!(!f.db.get(&kept.id, "").await.unwrap().has_password);
    let refused = f.db.save(SaveInput { draft: draft("from url"), pending_id: pending, ..SaveInput::default() }).await;
    assert_eq!(code(refused), Code::DatabasePasswordExpired);
}

#[tokio::test]
async fn a_provided_password_is_given_once_and_not_for_long() {
    let f = Fixture::new().await;
    let c = f.save(Draft { save_mode: Some(SaveMode::Never), ..draft("asked") }, "").await.unwrap();
    let provide = |text: &str| f.db.provide_secret(&c.id, "", Secrets { password: secret(text), ..Secrets::default() }, None);
    provide(CANARY).await.unwrap();
    assert_eq!((password_of(&f, &c.id).await, password_of(&f, &c.id).await), (Some(CANARY.into()), None));
    provide(CANARY).await.unwrap();
    f.clock.advance(PROVIDED_TTL + Duration::from_millis(1));
    assert_eq!(password_of(&f, &c.id).await, None);
    assert_eq!(code(provide("").await), Code::DatabaseInvalidConnection);
    assert_eq!(code(provide(&"p".repeat(MAX_SECRET_BYTES + 1)).await), Code::DatabaseInvalidConnection);
    let other = f.save(draft("saved"), CANARY).await.unwrap();
    let refused = f.db.provide_secret(&other.id, "", Secrets { password: secret("x"), ..Secrets::default() }, None).await;
    assert_eq!(code(refused), Code::DatabaseInvalidConnection);
    for i in 0..=MAX_PROVIDED {
        f.db.memory.provide(&format!("c{i}"), Slot::Password, secret("x"), f.clock.as_ref());
        f.clock.advance(Duration::from_millis(1));
    }
    assert!(f.db.memory.take_provided("c0", Slot::Password, f.clock.as_ref()).is_none());
    assert!(f.db.memory.take_provided("c1", Slot::Password, f.clock.as_ref()).is_some());
}

#[tokio::test]
async fn the_password_of_a_url_goes_only_where_the_url_said() {
    let f = Fixture::new().await;
    let parsed = async |url: String| f.db.parse_url(&url).await.unwrap();
    let with = |d: Draft, handle: &str| SaveInput { draft: d, pending_id: handle.to_owned(), ..SaveInput::default() };

    let found = parsed(url()).await;
    let c = f.db.save(with(draft("shop"), &found.pending_id)).await.unwrap();
    assert_eq!(password_of(&f, &c.id).await, Some(CANARY.into()));
    // Once only.
    assert_eq!(code(f.db.save(with(draft("again"), &found.pending_id)).await), Code::DatabasePasswordExpired);

    let refused = async |change: fn(&mut Draft)| {
        let handle = parsed(format!("{}?sslmode=verify-full", url())).await.pending_id;
        let mut d = draft("elsewhere");
        d.ssl_mode = SslChoice::Mode(SslMode::VerifyFull);
        change(&mut d);
        f.db.save(with(d, &handle)).await
    };
    let invalid = Code::DatabaseInvalidConnection;
    assert_eq!(code(refused(|d| d.settings.host = "attacker.example".to_owned()).await), invalid);
    assert_eq!(code(refused(|d| d.port = 5433).await), invalid);
    assert_eq!(code(refused(|d| d.ssl_mode = SslChoice::Mode(SslMode::VerifyCa)).await), invalid);
    assert_eq!(code(refused(|d| d.ssl_mode = SslChoice::Default).await), invalid);
    assert_eq!(code(refused(|d| d.settings.ssh_config_id = "ssh-global".to_owned()).await), invalid);

    // The CA file the URL named is part of where its password may go: without it `require` would
    // send the password to a server nothing checks.
    let handle = parsed(format!("{}?sslmode=require&sslrootcert=/ca.pem", url())).await.pending_id;
    let mut d = draft("with ca");
    d.ssl_mode = SslChoice::Mode(SslMode::Require);
    assert_eq!(code(f.db.save(with(d.clone(), &handle)).await), invalid);
    d.settings.ssl_ca_path = "/other-ca.pem".to_owned();
    assert_eq!(code(f.db.save(with(d.clone(), &handle)).await), invalid);
    d.settings.ssl_ca_path = "/ca.pem".to_owned();
    assert!(f.db.save(with(d, &handle)).await.unwrap().has_password);

    // A URL that named no CA file: one chosen at the save keeps the password.
    let handle = parsed(format!("{}?sslmode=verify-full", url())).await.pending_id;
    let mut d = draft("ca chosen later");
    d.ssl_mode = SslChoice::Mode(SslMode::VerifyFull);
    d.settings.ssl_ca_path = "/ca.pem".to_owned();
    assert!(f.db.save(with(d, &handle)).await.unwrap().has_password);

    // An explicit password wins.
    let found = parsed(url()).await;
    let mut input = with(draft("explicit"), &found.pending_id);
    input.secrets.password = secret("explicit");
    let c = f.db.save(input).await.unwrap();
    assert_eq!(password_of(&f, &c.id).await, Some("explicit".into()));

    // A save refused for a taken name leaves the pending password for the next save.
    let found = parsed(url()).await;
    assert_eq!(code(f.db.save(with(draft("shop"), &found.pending_id)).await), Code::DatabaseNameTaken);
    let saved = f.db.save(with(draft("after"), &found.pending_id)).await.unwrap();
    assert_eq!(password_of(&f, &saved.id).await, Some(CANARY.into()));
}

#[tokio::test]
async fn pending_passwords_expire_and_are_bounded() {
    let f = Fixture::new().await;
    let save = |name: &str, handle: String| f.db.save(SaveInput { draft: draft(name), pending_id: handle, ..SaveInput::default() });
    let old = f.db.parse_url(&url()).await.unwrap().pending_id;
    f.clock.advance(PENDING_TTL + Duration::from_millis(1));
    assert_eq!(code(save("late", old).await), Code::DatabasePasswordExpired);
    let mut handles = Vec::new();
    for _ in 0..=MAX_PENDING {
        f.clock.advance(Duration::from_millis(1));
        handles.push(f.db.parse_url(&url()).await.unwrap().pending_id);
    }
    assert_eq!(code(save("evicted", handles[0].clone()).await), Code::DatabasePasswordExpired);
    assert!(save("kept", handles[1].clone()).await.unwrap().has_password);
    let too_long = format!("postgres://app:{}@db.example/shop", "p".repeat(MAX_SECRET_BYTES + 1));
    assert_eq!(code(f.db.parse_url(&too_long).await), Code::DatabaseInvalidURL);
}

/// Whether the database file or its log holds any piece of the ciphertext of `old`. The header of
/// the envelope before it is the same in every record.
fn left_in(f: &Fixture, old: &[u8]) -> bool {
    let files = ["", "-wal"].map(|side| std::fs::read(f.dir.join(format!("{}{side}", fugue_storage::DB_FILE_NAME))).unwrap_or_default());
    let field = br#""ciphertext":""#;
    let start = old.windows(field.len()).position(|at| at == field).unwrap() + field.len();
    let held = |bytes: &Vec<u8>, piece: &[u8]| bytes.windows(piece.len()).any(|at| at == piece);
    files.iter().any(|bytes| old[start..].as_chunks::<32>().0.iter().any(|piece| held(bytes, piece)))
}

async fn sealed(f: &Fixture) -> Vec<u8> {
    let read = f.store.call(|conn| {
        let row = conn.query_row("SELECT sealed_body FROM database_connections", [], |row| row.get::<_, Vec<u8>>(0));
        row.map_err(|e| fugue_storage::db_error("read the sealed body", e))
    });
    read.await.unwrap()
}

/// A connection that keeps no secret, so that no removal of one empties the log for it.
fn long_and_without_secrets() -> Draft {
    let mut d = Draft { save_mode: Some(SaveMode::Never), ..draft("shop") };
    d.settings.host = format!("{}example", "long-host.".repeat(20));
    d
}

#[tokio::test]
async fn a_replaced_or_removed_connection_is_in_no_file_of_the_database() {
    let f = Fixture::new().await;
    let c = f.save(long_and_without_secrets(), "").await.unwrap();
    let old = sealed(&f).await;
    let mut moved_host = draft_of(&c);
    moved_host.settings.host = "b.example".to_owned();
    let c = update(&f, moved_host).await;
    assert!(!left_in(&f, &old), "replaced");

    let old = sealed(&f).await;
    f.db.delete(c.id, String::new()).await.unwrap();
    assert!(!left_in(&f, &old), "removed");
}

/// A move parts the connection from its secrets in a write of its own, which empties the log even
/// when the write of the new endpoint then fails.
#[tokio::test]
async fn what_a_move_parted_is_in_no_file_when_the_save_then_fails() {
    let f = Fixture::new().await;
    let mut long = draft("shop");
    long.settings.host = format!("{}example", "long-host.".repeat(20));
    let c = f.save(long, CANARY).await.unwrap();
    let old = sealed(&f).await;
    // Without the record, the removal of the secret after the parting commits nothing.
    f.run("DELETE FROM secret_records".to_owned()).await;
    // The first write of the connection passes and the second fails.
    f.run(
        "CREATE TABLE written (x); CREATE TRIGGER refused BEFORE UPDATE ON database_connections \
         WHEN EXISTS (SELECT 1 FROM written) BEGIN SELECT RAISE(ABORT, 'no'); END; \
         CREATE TRIGGER noted AFTER UPDATE ON database_connections BEGIN INSERT INTO written VALUES (1); END"
            .to_owned(),
    )
    .await;
    let mut moved_host = draft_of(&c);
    moved_host.settings.host = "b.example".to_owned();
    moved_host.save_mode = Some(SaveMode::Never);

    f.db.save(SaveInput { draft: moved_host, ..SaveInput::default() }).await.unwrap_err();

    assert!(!left_in(&f, &old));
}

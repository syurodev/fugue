use fugue_platform::errcode::Code;
use fugue_storage::db_error;

use super::{refused, start, value, Fixture};
use crate::{ChangesError, Owner, Scope};

#[tokio::test]
async fn a_value_is_sealed_listed_without_it_and_opened_only_unlocked() {
    let f = Fixture::unlocked().await;
    let (meta, sequence) = f.secrets.put(Scope::global(), "api", "the key", value("0123456789")).await.unwrap();
    assert_eq!(sequence, 1);
    assert_eq!(f.secrets.open(Owner::User, &meta.secret_id).await.unwrap().reveal(), b"0123456789");
    let sealed: Vec<u8> =
        f.store.call(|conn| Ok(conn.query_row("SELECT sealed_value FROM secret_records", [], |r| r.get(0)).unwrap())).await.unwrap();
    assert!(!sealed.windows(10).any(|w| w == b"0123456789"));

    f.vault.lock();
    let listed = f.secrets.list(None).await.unwrap();
    assert_eq!((listed.len(), listed[0].name.as_str(), listed[0].description.as_str()), (1, "api", "the key"));
    assert_eq!(f.secrets.snapshot().await.unwrap().sequence, 1);
    let locked = (Code::FailedPrecondition, "vault is locked".to_owned());
    assert_eq!(refused(f.secrets.open(Owner::User, &meta.secret_id).await), locked);
    assert_eq!(refused(f.secrets.put(Scope::global(), "api", "", value("x")).await), locked);
    assert_eq!(refused(f.secrets.delete(&meta.secret_id).await), locked);
    assert!(f.secrets.known_values().await.unwrap().values.is_empty());
}

#[tokio::test]
async fn what_put_refuses() {
    let f = Fixture::unlocked().await;
    let put = |scope: Scope, name: &'static str, description: String, secret: Vec<u8>| {
        let secrets = f.secrets.clone();
        async move { refused(secrets.put(scope, name, &description, fugue_platform::redact::Secret::new(secret)).await).0 }
    };
    let ok = || (Scope::global(), String::new(), b"v".to_vec());
    for name in ["", "-a", ".a", "a b", "é", "ssh.key", "SSH.key", "Database.pw", "argocd.t"] {
        let (scope, description, secret) = ok();
        assert_eq!(put(scope, name, description, secret).await, Code::SecretsInvalidName, "{name}");
    }
    let (scope, _, secret) = ok();
    assert_eq!(put(scope, "a", "d".repeat(257), secret).await, Code::InvalidArgument);
    for secret in [Vec::new(), vec![b'x'; 64 * 1024 + 1]] {
        assert_eq!(put(Scope::global(), "a", String::new(), secret).await, Code::SecretsValueTooLarge);
    }
    for scope in [Scope::workspace(""), Scope { kind: "global".into(), id: "w".into() }, Scope { kind: "other".into(), id: String::new() }]
    {
        assert_eq!(put(scope, "a", String::new(), b"v".to_vec()).await, Code::InvalidArgument);
    }
    assert_eq!(refused(f.secrets.delete("").await).0, Code::InvalidArgument);
    assert_eq!(refused(f.secrets.delete("none").await).0, Code::StoreRecordNotFound);
    assert!(f.secrets.list(None).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_second_put_replaces_the_value_and_keeps_the_identity() {
    let f = Fixture::unlocked().await;
    let first = f.secrets.put(Scope::workspace("w1"), "api", "", value("old-value")).await.unwrap().0;
    f.clock.advance(std::time::Duration::from_secs(5));
    let second = f.secrets.put(Scope::workspace("w1"), "api", "new", value("new-value")).await.unwrap().0;
    assert_eq!((&second.secret_id, second.created_at), (&first.secret_id, first.created_at));
    assert!(second.updated_at > first.updated_at);
    assert_eq!(f.secrets.open(Owner::User, &first.secret_id).await.unwrap().reveal(), b"new-value");
    assert_eq!(f.secrets.list(Some(Scope::workspace("w1"))).await.unwrap(), vec![second]);
    assert!(f.secrets.list(Some(Scope::workspace("w2"))).await.unwrap().is_empty());
    assert_eq!(refused(f.secrets.list(Some(Scope { kind: String::new(), id: "w1".into() })).await).0, Code::InvalidArgument);
}

#[tokio::test]
async fn a_row_moved_to_another_name_or_scope_does_not_open() {
    for statement in [
        "UPDATE secret_records SET name = 'other'",
        "UPDATE secret_records SET scope_kind = 'workspace', scope_id = 'w'",
        "UPDATE secret_records SET secret_id = 'other'",
    ] {
        let f = Fixture::unlocked().await;
        let id = f.put("api", "0123456789").await;
        f.run(statement).await;
        let id = if statement.contains("secret_id") { "other" } else { &id };
        assert!(f.secrets.open(Owner::User, id).await.is_err(), "{statement}");
        assert!(f.secrets.known_values().await.unwrap().failed.is_some(), "{statement}");
    }
}

#[tokio::test]
async fn an_owned_record_is_out_of_reach_of_the_public_calls() {
    let f = Fixture::unlocked().await;
    let owned = f.secrets.put_owned(Owner::Ssh, Scope::global(), "ssh.host", "", value("passphrase-1")).await.unwrap();
    assert!(f.secrets.list(None).await.unwrap().is_empty());
    let snapshot = f.secrets.snapshot().await.unwrap();
    assert_eq!((snapshot.secrets.len(), snapshot.sequence), (0, 0));
    assert_eq!(refused(f.secrets.open(Owner::User, &owned.secret_id).await).0, Code::StoreRecordNotFound);
    assert_eq!(refused(f.secrets.open(Owner::Database, &owned.secret_id).await).0, Code::StoreRecordNotFound);
    assert_eq!(refused(f.secrets.delete(&owned.secret_id).await).0, Code::StoreRecordNotFound);
    assert_eq!(refused(f.secrets.delete_owned(Owner::User, &owned.secret_id).await).0, Code::InvalidArgument);
    assert_eq!(refused(f.secrets.put_owned(Owner::User, Scope::global(), "api", "", value("x")).await).0, Code::InvalidArgument);
    assert_eq!(refused(f.secrets.put_owned(Owner::Ssh, Scope::global(), "database.x", "", value("x")).await).0, Code::SecretsInvalidName);
    assert_eq!(f.secrets.known_values().await.unwrap().values.len(), 1);
    f.secrets.delete_owned(Owner::Ssh, &owned.secret_id).await.unwrap();
    assert!(f.secrets.known_values().await.unwrap().values.is_empty());
}

#[tokio::test]
async fn a_record_never_changes_hands() {
    let f = Fixture::unlocked().await;
    f.put("api", "0123456789").await;
    // A name a user holds from before the prefixes were reserved.
    f.run("UPDATE secret_records SET name = 'ssh.host'").await;
    let taken = f.secrets.put_owned(Owner::Ssh, Scope::global(), "ssh.host", "", value("x")).await;
    assert_eq!(refused(taken), (Code::SecretsInvalidName, "secret name is reserved".to_owned()));
}

#[tokio::test]
async fn a_scope_holds_512_secrets_per_owner() {
    let f = Fixture::unlocked().await;
    f.run(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 512)
         INSERT INTO secret_records SELECT 'seed' || i, 'global', '', 'n' || i, '', 'v1', x'00', 0, 0, '' FROM n",
    )
    .await;
    let full = f.secrets.put(Scope::global(), "one-more", "", value("x")).await;
    assert_eq!(refused(full).0, Code::SecretsLimitExceeded);
    // A replacement, another scope and another owner still fit.
    f.put("n1", "x").await;
    f.secrets.put(Scope::workspace("w"), "one-more", "", value("x")).await.unwrap();
    f.secrets.put_owned(Owner::Ssh, Scope::global(), "ssh.host", "", value("x")).await.unwrap();
}

#[tokio::test]
async fn the_journal_keeps_4096_rows_and_says_when_a_cursor_fell_off() {
    let f = Fixture::unlocked().await;
    f.run(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 4096)
         INSERT INTO secret_events (kind, secret_id, scope_kind, scope_id, name, recorded_at)
         SELECT 'secret_put', 's', 'global', '', 'n', 0 FROM n",
    )
    .await;
    let id = f.put("api", "0123456789").await;
    f.secrets.delete(&id).await.unwrap();
    let changes = f.secrets.changes_since(4096).await.unwrap();
    let kinds: Vec<_> = changes.iter().map(|c| (c.sequence, c.kind.as_str())).collect();
    assert_eq!(kinds, [(4097, "secret_put"), (4098, "secret_deleted")]);
    // Rows 1 and 2 are gone, so the oldest is 3.
    assert_eq!(f.secrets.changes_since(0).await.unwrap().len(), 4096);
    assert_eq!(f.secrets.changes_since(2).await.unwrap().len(), 4096);
    assert!(matches!(f.secrets.changes_since(1).await, Err(ChangesError::TooOld)));
}

/// A lock while a write is queued ends its epoch, even when the vault is unlocked again before
/// the write runs.
#[tokio::test]
async fn a_put_does_not_commit_in_a_later_unlock() {
    let f = Fixture::unlocked().await;
    let release = f.hold_storage().await;
    let mut put = Box::pin(f.secrets.put(Scope::global(), "api", "", value("0123456789")));
    assert!(!start(put.as_mut()).await);
    f.vault.lock();
    f.unlock().await;
    release.send(()).unwrap();
    assert_eq!(refused(put.await), (Code::FailedPrecondition, "vault is locked".to_owned()));
    assert!(f.secrets.list(None).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_delete_does_not_commit_in_a_later_unlock() {
    let f = Fixture::unlocked().await;
    let id = f.put("api", "0123456789").await;
    let release = f.hold_storage().await;
    let mut delete = Box::pin(f.secrets.delete(&id));
    assert!(!start(delete.as_mut()).await);
    f.vault.lock();
    f.unlock().await;
    release.send(()).unwrap();
    assert_eq!(refused(delete.await), (Code::FailedPrecondition, "vault is locked".to_owned()));
    assert_eq!(f.secrets.list(None).await.unwrap().len(), 1);
}

/// Whether the database file or its log holds any piece of the ciphertext of `old`. The header of
/// the envelope before it is the same in every record.
fn left_in(dir: &std::path::Path, old: &[u8]) -> bool {
    let files = ["", "-wal"].map(|side| std::fs::read(dir.join(format!("{}{side}", fugue_storage::DB_FILE_NAME))).unwrap_or_default());
    let field = br#""ciphertext":""#;
    let start = old.windows(field.len()).position(|at| at == field).unwrap() + field.len();
    let held = |bytes: &Vec<u8>, piece: &[u8]| bytes.windows(piece.len()).any(|at| at == piece);
    files.iter().any(|bytes| old[start..].as_chunks::<32>().0.iter().any(|piece| held(bytes, piece)))
}

async fn sealed(f: &Fixture) -> Vec<u8> {
    let read = f.store.call(|conn| {
        let row = conn.query_row("SELECT sealed_value FROM secret_records", [], |row| row.get::<_, Vec<u8>>(0));
        row.map_err(|e| db_error("read the sealed value", e))
    });
    read.await.unwrap()
}

#[tokio::test]
async fn a_replaced_or_removed_secret_is_in_no_file_of_the_database() {
    let f = Fixture::unlocked().await;
    let id = f.put("api", &"long-old-value-".repeat(40)).await;
    let old = sealed(&f).await;
    f.put("api", "short").await;
    assert!(!left_in(&f.dir, &old), "replaced");

    f.put("api", &"long-new-value-".repeat(40)).await;
    let old = sealed(&f).await;
    f.secrets.delete(&id).await.unwrap();
    assert!(!left_in(&f.dir, &old), "removed");
}

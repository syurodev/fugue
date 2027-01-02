//! The database connections as the Go host stored them (`storage/testdata/go_written`): the rows,
//! their passwords and the name the Go host gives a password's record.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::sync::Arc;

use fugue_platform::clock::SystemClock;
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_platform::redact::Secret;
use fugue_secretstore::{Owner, Scope as SecretScope, SecretStore};
use fugue_storage::{db_error, Store};
use fugue_vault::{SqlKeyringStore, Vault};

use super::{draft_of, secret, Recorder};
use crate::memory::Slot;
use crate::{Auth, Database, Engine, Listed, Listing, Parts, SaveInput, SaveMode, Scope, ScopeKind, Secrets, Settings, SslMode};

const DATABASE: &[u8] = include_bytes!("../../../storage/testdata/go_written/database.fixture");
const WORKSPACE: &str = "contract-ws-1";

/// What was typed into each connection on the Go host, in the order of the list.
fn expected() -> [Want; 4] {
    let settings = |name: &str| Settings {
        name: name.into(),
        host: "db.example".into(),
        user: "app".into(),
        env_label: "uat".into(),
        ..Settings::default()
    };
    let global = Scope { kind: ScopeKind::Global, workspace_id: String::new() };
    let plain = |name: &str| Want {
        settings: settings(name),
        engine: Engine::Postgres,
        port: 5432,
        auth: Auth::UserPassword,
        save_mode: SaveMode::Forever,
        ssl_mode: SslMode::Require,
        scope: global.clone(),
        has_password: true,
        has_key_password: false,
    };
    let full = Want {
        settings: Settings {
            database: "orders".into(),
            ssl_ca_path: "/etc/go-fixture/ca.pem".into(),
            ssl_cert_path: "/etc/go-fixture/client.pem".into(),
            ssl_key_path: "/etc/go-fixture/client.key".into(),
            env_label: "prod".into(),
            color: "#aa3355".into(),
            comment: "made on go <&>".into(),
            schema_filter: vec!["public".into(), "audit".into()],
            sensitive_columns: vec!["users.email".into()],
            warn_before_prod_writes: false,
            ..settings("go-full")
        },
        engine: Engine::MySql,
        port: 6543,
        ssl_mode: SslMode::VerifyFull,
        has_key_password: true,
        ..plain("go-full")
    };
    let never = Want { save_mode: SaveMode::Never, has_password: false, ..plain("go-never") };
    let scoped = Want { scope: Scope { kind: ScopeKind::Workspace, workspace_id: WORKSPACE.into() }, ..plain("go-scoped") };
    [full, never, plain("go-password"), scoped]
}

struct Want {
    settings: Settings,
    engine: Engine,
    port: u16,
    auth: Auth,
    save_mode: SaveMode,
    ssl_mode: SslMode,
    scope: Scope,
    has_password: bool,
    has_key_password: bool,
}

async fn records(store: &Store, connection: &str) -> Vec<String> {
    let like = format!("database.{connection}.%");
    store
        .call(move |conn| {
            let fail = |e| db_error("read the records", e);
            let mut statement = conn.prepare("SELECT name FROM secret_records WHERE name LIKE ?1 ORDER BY name").map_err(fail)?;
            let rows = statement.query_map([like], |row| row.get(0)).map_err(fail)?;
            rows.collect::<Result<Vec<String>, _>>().map_err(fail)
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn what_the_go_host_saved_is_read_and_its_password_record_taken_over() {
    let dir = std::env::temp_dir().join(format!("fugue-database-go-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join("fugue.db")).unwrap();
    file.write_all(DATABASE).unwrap();
    drop(file);
    let store = Arc::new(Store::open(&dir, &SystemClock, &Sequence::new("host")).unwrap());
    let vault =
        Vault::new(SqlKeyringStore::new(Arc::clone(&store)), &Sequence::new("vault"), Arc::new(OsRandom), Arc::new(SystemClock)).unwrap();
    vault.unlock(secret("master-pw")).await.unwrap();
    let unlocked = vault.clone();
    let secrets = SecretStore::new(Arc::clone(&store), vault.clone(), Arc::new(SystemClock), Arc::new(Sequence::new("rust")));
    let db = Database::new(Parts {
        store: Arc::clone(&store),
        vault,
        secrets,
        clock: Arc::new(SystemClock),
        ids: Arc::new(Sequence::new("rust-conn")),
        random: Arc::new(OsRandom),
        ssh: None,
        host: Arc::new(Recorder::default()),
        home: std::path::PathBuf::new(),
    });

    let Listing::Full(listed) = db.list(WORKSPACE).await.unwrap() else { panic!("the vault is unlocked") };
    let open: Vec<_> = listed
        .into_iter()
        .map(|listed| match listed {
            Listed::Open(c) => *c,
            Listed::Damaged(row) => panic!("a row of the Go host does not open: {}", row.name),
        })
        .collect();
    assert_eq!(open.len(), 4);
    for (read, want) in open.iter().zip(expected()) {
        assert_eq!(read.settings, want.settings);
        assert_eq!(
            (read.engine, read.port, read.auth, read.save_mode, read.ssl_mode, &read.scope, read.has_password, read.has_key_password),
            (want.engine, want.port, want.auth, want.save_mode, want.ssl_mode, &want.scope, want.has_password, want.has_key_password),
            "{}",
            want.settings.name
        );
    }
    for (connection, slot, kept) in [
        (&open[0], Slot::Password, "go-db-password-4"),
        (&open[0], Slot::KeyPassword, "go-db-key-password"),
        (&open[2], Slot::Password, "go-db-password-2"),
        (&open[3], Slot::Password, "go-db-password-3"),
    ] {
        let read = db.secret(connection, slot).await.unwrap().unwrap();
        assert_eq!(read.as_slice(), kept.as_bytes(), "{}", connection.settings.name);
    }

    let [first, second] = Slot::Password.secret_names(&open[2].id);
    assert_eq!(records(&store, &open[2].id).await, [first]);
    // A save that was cut short left a record under the second name too.
    let left = SecretStore::new(Arc::clone(&store), unlocked, Arc::new(SystemClock), Arc::new(Sequence::new("left")));
    let global = SecretScope { kind: "global".to_owned(), id: String::new() };
    let value = Secret::new(b"left-over-password".to_vec());
    left.put_owned(Owner::Database, global, &second, "", value).await.unwrap();
    assert_eq!(records(&store, &open[2].id).await.len(), 2);
    let secrets = Secrets { password: secret("rust-db-password"), ..Secrets::default() };
    let saved = db.save(SaveInput { draft: draft_of(&open[2]), secrets, ..SaveInput::default() }).await.unwrap();
    assert_eq!(records(&store, &saved.id).await, [second]);
    let read = db.secret(&saved, Slot::Password).await.unwrap().unwrap();
    assert_eq!(read.as_slice(), b"rust-db-password");

    // The next one is written under the first name again, over nothing of the one before.
    let secrets = Secrets { password: secret("third-db-password"), ..Secrets::default() };
    let saved = db.save(SaveInput { draft: draft_of(&saved), secrets, ..SaveInput::default() }).await.unwrap();
    let names = [format!("database.{}.password", saved.id), format!("database.{}.password.2", saved.id)];
    assert_eq!(Slot::Password.secret_names(&saved.id), names);
    assert_eq!(records(&store, &saved.id).await, [names[0].clone()]);
    let read = db.secret(&saved, Slot::Password).await.unwrap().unwrap();
    assert_eq!(read.as_slice(), b"third-db-password");

    db.close().await;
    store.close(std::time::Duration::from_secs(10)).await.unwrap();
    fs::remove_dir_all(&dir).unwrap();
}

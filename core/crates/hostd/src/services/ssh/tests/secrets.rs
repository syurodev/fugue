//! Where a passphrase or password goes, and what a lock takes away.

use super::*;

const SECRET: &str = "correct-horse-battery";

#[tokio::test]
async fn a_saved_secret_is_sealed_and_never_shown() {
    let fx = Fixture::new().await;
    let saved = fx.save_with(draft("db"), SECRET).await.unwrap();
    assert!(saved.has_secret);
    assert_eq!(fx.records().await, [(format!("ssh.{}", saved.id), "sshconn".to_owned())]);
    assert!(fx.mask.generation() >= 1, "the redactor did not learn the secret");

    let sealed = fx
        .store
        .call(|conn| {
            conn.query_row("SELECT sealed_body FROM ssh_configs", [], |row| row.get::<_, Vec<u8>>(0))
                .map_err(|e| db_error("read the row", e))
        })
        .await
        .unwrap();
    for plain in [SECRET, "host.test", "deploy"] {
        assert!(!sealed.windows(plain.len()).any(|w| w == plain.as_bytes()), "{plain} is stored in the clear");
    }
    let log = fs::read_to_string(fx.ssh.logger.path()).unwrap_or_default();
    assert!(!log.contains(SECRET));

    // A save without a secret keeps the stored one.
    let renamed = fx.save(Draft { name: "db 2".to_owned(), ..edit(&saved) }).await.unwrap();
    assert!(renamed.has_secret);
    assert_eq!(fx.records().await.len(), 1);

    let cleared = match fx.ssh.save(edit(&renamed), Secret::new(Vec::new()), true, false, String::new()).await.unwrap() {
        super::super::save::Saved::Done(config) => *config,
        super::super::save::Saved::Confirm { .. } => panic!("unexpected confirmation required"),
    };
    assert!(!cleared.has_secret);
    assert!(fx.records().await.is_empty());
}

#[tokio::test]
async fn the_save_mode_decides_where_the_secret_goes() {
    let fx = Fixture::new().await;
    let saved = fx.save_with(draft("db"), SECRET).await.unwrap();

    let until = Draft { save_mode: Some(SaveMode::UntilRestart), ..edit(&saved) };
    let kept = fx.save_with(until, "another-one").await.unwrap();
    assert!(kept.has_secret);
    assert!(fx.records().await.is_empty(), "the stored secret outlived the change of mode");
    assert_eq!(fx.ssh.held.kept(&kept.id).as_deref(), Some(&b"another-one"[..]));
    let again = fx.save(edit(&kept)).await.unwrap();
    assert!(again.has_secret, "a save without a secret dropped the kept one");

    fx.vault.lock();
    assert_eq!(fx.ssh.held.kept(&kept.id), None);
    fx.unlock().await;
    assert!(!fx.ssh.get(kept.id.clone(), String::new()).await.unwrap().has_secret);

    let never = Draft { save_mode: Some(SaveMode::Never), ..edit(&kept) };
    let never = fx.save_with(never, SECRET).await.unwrap();
    assert!(!never.has_secret);
    assert!(fx.records().await.is_empty());
    assert_eq!(fx.ssh.held.kept(&never.id), None);
}

#[tokio::test]
async fn a_secret_is_refused_where_none_belongs() {
    let fx = Fixture::new().await;
    let agent = Draft { auth: Some(Auth::Agent), ..draft("agent") };
    refused(fx.save_with(agent, SECRET).await, Code::SSHInvalidConfig, "ssh-agent authentication takes no secret");
    let both = fx.ssh.save(draft("both"), Secret::new(SECRET.into()), true, false, String::new()).await;
    refused(both, Code::SSHInvalidConfig, "secret and clear_secret cannot be combined");
    let long = "x".repeat(4097);
    refused(fx.save_with(draft("long"), &long).await, Code::SSHInvalidConfig, "secret must be at most 4096 bytes");
    assert!(fx.records().await.is_empty());
    fx.save_with(draft("long"), &long[1..]).await.unwrap();
}

#[tokio::test]
async fn a_provided_secret_is_for_a_configuration_that_saves_none() {
    let fx = Fixture::new().await;
    let provide = |id: &str, secret: &str| fx.ssh.provide_secret(id.to_owned(), String::new(), Secret::new(secret.into()));
    let stored = fx.save(draft("stored")).await.unwrap();
    let wrong = "only a configuration with save_mode NEVER takes a provided secret";
    refused(provide(&stored.id, SECRET).await, Code::SSHInvalidConfig, wrong);

    let never = fx.save(Draft { save_mode: Some(SaveMode::Never), ..draft("never") }).await.unwrap();
    for secret in [String::new(), "x".repeat(4097)] {
        refused(provide(&never.id, &secret).await, Code::SSHInvalidConfig, "secret must be between 1 and 4096 bytes");
    }
    refused(provide("unknown", SECRET).await, Code::SSHNotFound, "ssh configuration not found");
    provide(&never.id, SECRET).await.unwrap();
    assert_eq!(fx.ssh.held.provided(&never.id).as_deref(), Some(SECRET.as_bytes()));
    assert!(fx.records().await.is_empty());

    fx.vault.lock();
    assert_eq!(fx.ssh.held.provided(&never.id), None);
    refused(provide(&never.id, SECRET).await, Code::FailedPrecondition, "vault is locked");
}

#[tokio::test(start_paused = true)]
async fn a_provided_secret_is_held_for_two_minutes() {
    let held = Arc::new(super::super::held::Held::default());
    let value = |text: &str| Secret::new(text.as_bytes().to_vec());
    let purpose = |host| super::super::held::Purpose::new(Auth::Password, host, 22, "me", "", "");
    held.provide("a", purpose("h"), value("one"));
    tokio::time::sleep(Duration::from_secs(100)).await;
    // A later one takes its place, with its own two minutes.
    held.provide("a", purpose("h"), value("two"));
    tokio::time::sleep(Duration::from_secs(119)).await;
    assert_eq!(held.provided("a").as_deref(), Some(&b"two"[..]));
    // An attempt that asks something else neither gets it nor uses it up.
    assert!(held.take("a", &purpose("other")).is_none() && held.provided("a").is_some());
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(held.provided("a"), None);
}

#[tokio::test]
async fn a_locked_vault_refuses_every_change_and_withholds_details() {
    let fx = Fixture::new().await;
    let saved = fx.save_with(draft("db"), SECRET).await.unwrap();
    fx.vault.lock();

    let Listing::Withheld(summaries) = fx.ssh.list(String::new()).await.unwrap() else { panic!("details of a locked vault") };
    assert_eq!(summaries.len(), 1);
    assert_eq!((summaries[0].0.as_str(), summaries[0].1.as_str()), (saved.id.as_str(), "db"));

    let id = || saved.id.clone();
    let locked = "vault is locked";
    refused(fx.ssh.get(id(), String::new()).await, Code::FailedPrecondition, locked);
    refused(fx.save(edit(&saved)).await, Code::FailedPrecondition, locked);
    refused(fx.ssh.delete(id(), String::new(), true).await, Code::FailedPrecondition, locked);
    refused(fx.ssh.duplicate(id(), String::new(), String::new()).await, Code::FailedPrecondition, locked);
    assert_eq!(fx.records().await.len(), 1);
}

/// Whether the database file or its log holds any piece of the ciphertext of `old`. The header of
/// the envelope before it is the same in every record.
fn left_in(fx: &Fixture, old: &[u8]) -> bool {
    let data = fx.dir.join("data");
    let files = ["", "-wal"].map(|side| fs::read(data.join(format!("{}{side}", fugue_storage::DB_FILE_NAME))).unwrap_or_default());
    let field = br#""ciphertext":""#;
    let start = old.windows(field.len()).position(|at| at == field).unwrap() + field.len();
    let held = |bytes: &Vec<u8>, piece: &[u8]| bytes.windows(piece.len()).any(|at| at == piece);
    files.iter().any(|bytes| old[start..].as_chunks::<32>().0.iter().any(|piece| held(bytes, piece)))
}

async fn sealed_body(fx: &Fixture) -> Vec<u8> {
    let read = fx.store.call(|conn| {
        let row = conn.query_row("SELECT sealed_body FROM ssh_configs", [], |row| row.get::<_, Vec<u8>>(0));
        row.map_err(|e| db_error("read the row", e))
    });
    read.await.unwrap()
}

#[tokio::test]
async fn a_replaced_or_removed_configuration_is_in_no_file_of_the_database() {
    let fx = Fixture::new().await;
    // It keeps no secret, so that no removal of one empties the log for it.
    let long = Draft { host: format!("{}test", "long-host.".repeat(20)), save_mode: Some(SaveMode::Never), ..draft("db") };
    let saved = fx.save(long).await.unwrap();
    let old = sealed_body(&fx).await;
    let replaced = fx.save(Draft { host: "b.test".to_owned(), ..edit(&saved) }).await.unwrap();
    assert!(!left_in(&fx, &old), "replaced");

    let old = sealed_body(&fx).await;
    fx.ssh.delete(replaced.id, String::new(), true).await.unwrap();
    assert!(!left_in(&fx, &old), "removed");
}

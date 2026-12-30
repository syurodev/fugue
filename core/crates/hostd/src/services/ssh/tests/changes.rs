//! What a change of a configuration does to its secret, and what a change leaves behind.

use fugue_secretstore::Owner;
use fugue_storage::rusqlite::Connection;

use super::*;

const SECRET: &str = "given-for-the-old-one";

/// The value the row of `id` names, when it names one.
async fn stored(fx: &Fixture, id: &str) -> Option<String> {
    let (vault, id) = (fx.vault.clone(), id.to_owned());
    let read = move |conn: &mut Connection| Ok(super::super::store::load_visible(conn, &id, "")?.open(&vault)?.1.secret_ref);
    let secret_ref = fx.store.call(read).await.unwrap();
    if secret_ref.is_empty() {
        return None;
    }
    let value = fx.ssh.secrets.open(Owner::Ssh, &secret_ref).await.unwrap();
    Some(String::from_utf8(value.reveal().clone()).unwrap())
}

fn password(mode: SaveMode) -> Draft {
    Draft { save_mode: Some(mode), ..draft("password") }
}

fn key_file(mode: SaveMode) -> Draft {
    Draft { auth: Some(Auth::KeyFile), key_path: "~/.ssh/id".to_owned(), save_mode: Some(mode), ..draft("key") }
}

/// Saves `before` with a secret, applies `change` without one, and says whether the secret stayed.
async fn survives(before: Draft, change: impl FnOnce(&mut Draft)) -> bool {
    let fx = Fixture::new().await;
    let saved = fx.save_with(before, SECRET).await.unwrap();
    assert!(saved.has_secret);
    let mut next = edit(&saved);
    change(&mut next);
    let after = fx.save(next).await.unwrap();
    let held = fx.ssh.held.kept(&after.id).is_some();
    let stayed = held || stored(&fx, &after.id).await.is_some();
    assert_eq!(after.has_secret, stayed, "the answer and what is kept disagree");
    assert_eq!(fx.records().await.len(), usize::from(stayed && !held), "a dropped secret stayed in the store");
    stayed
}

#[tokio::test]
async fn a_secret_does_not_follow_to_another_method_or_server() {
    for mode in [SaveMode::Forever, SaveMode::UntilRestart] {
        assert!(survives(password(mode), |d| d.name = "renamed".to_owned()).await, "{mode:?} name");
        assert!(!survives(password(mode), |d| d.host = "elsewhere.test".to_owned()).await, "{mode:?} host");
        assert!(!survives(password(mode), |d| d.port = 2222).await, "{mode:?} port");
        assert!(!survives(password(mode), |d| d.user = "someone".to_owned()).await, "{mode:?} user");
        let keyed = |d: &mut Draft| (d.auth, d.key_path) = (Some(Auth::KeyFile), "~/.ssh/id".to_owned());
        assert!(!survives(password(mode), keyed).await, "{mode:?} password to key file");
        assert!(!survives(key_file(mode), |d| d.auth = Some(Auth::Password)).await, "{mode:?} key file to password");
        assert!(!survives(key_file(mode), |d| d.key_path = "~/.ssh/other".to_owned()).await, "{mode:?} key path");
        let moved = |d: &mut Draft| (d.host, d.port, d.user) = ("elsewhere.test".to_owned(), 2222, "someone".to_owned());
        assert!(survives(key_file(mode), moved).await, "{mode:?} a passphrase goes to no server");
    }
}

#[tokio::test]
async fn a_password_does_not_follow_to_another_jump_and_a_new_one_is_taken() {
    let fx = Fixture::new().await;
    let jump = fx.save(draft("bastion")).await.unwrap();
    let saved = fx.save_with(draft("db"), SECRET).await.unwrap();
    let through = || Draft { proxy_jump_id: jump.id.clone(), ..edit(&saved) };
    assert!(!fx.save(through()).await.unwrap().has_secret);
    let moved = Draft { host: "elsewhere.test".to_owned(), ..through() };
    assert!(fx.save_with(moved, "given-for-the-new-one").await.unwrap().has_secret);
    assert_eq!(stored(&fx, &saved.id).await.as_deref(), Some("given-for-the-new-one"));
}

#[tokio::test]
async fn a_password_does_not_outlive_the_jump_it_went_through() {
    let fx = Fixture::new().await;
    let jump = fx.save(draft("bastion")).await.unwrap();
    let through = |draft: Draft| Draft { proxy_jump_id: jump.id.clone(), ..draft };
    let forever = fx.save_with(through(draft("forever")), SECRET).await.unwrap();
    let restart = Draft { save_mode: Some(SaveMode::UntilRestart), ..draft("restart") };
    let restart = fx.save_with(through(restart), SECRET).await.unwrap();
    let never = fx.save(through(Draft { save_mode: Some(SaveMode::Never), ..draft("never") })).await.unwrap();
    fx.ssh.provide_secret(never.id.clone(), String::new(), Secret::new(SECRET.into())).await.unwrap();
    let keyed = fx.save_with(through(key_file(SaveMode::Forever)), SECRET).await.unwrap();
    let mut events = fx.ssh.hub.subscribe("ssh", None).await.unwrap();
    events.take_snapshot();

    fx.ssh.delete(jump.id.clone(), String::new(), true).await.unwrap();
    for before in [&forever, &restart, &never] {
        let after = fx.ssh.get(before.id.clone(), String::new()).await.unwrap();
        assert!(!after.has_secret && after.proxy_jump_id.is_empty(), "{}", after.name);
    }
    assert_eq!(fx.ssh.held.kept(&restart.id), None);
    assert_eq!(fx.ssh.held.provided(&never.id), None);
    // A passphrase goes to no server.
    assert!(fx.ssh.get(keyed.id.clone(), String::new()).await.unwrap().has_secret);
    assert_eq!(stored(&fx, &keyed.id).await.as_deref(), Some(SECRET));
    assert_eq!(fx.records().await.len(), 1, "a dropped secret stayed in the store");
    let mut told = Vec::new();
    for _ in 0..4 {
        let event = tokio::time::timeout(Duration::from_secs(20), events.next()).await.unwrap().unwrap();
        told.push((event.kind, String::from_utf8(event.payload.to_vec()).unwrap()));
    }
    let kinds: Vec<_> = told.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(kinds, ["config_deleted", "config_saved", "config_saved", "config_saved"]);
    // What a client reads to know which configuration changed: a global one names no workspace.
    assert_eq!(told[0].1, format!(r#"{{"config_id":"{}"}}"#, jump.id));
    let mut saved: Vec<_> = told[1..].iter().map(|(_, payload)| payload.clone()).collect();
    let mut users = [&forever, &restart, &never].map(|user| format!(r#"{{"config_id":"{}"}}"#, user.id));
    saved.sort();
    users.sort();
    assert_eq!(saved, users);

    let own = fx.save(in_workspace("own", "w-1")).await.unwrap();
    fx.ssh.delete(own.id.clone(), "w-1".to_owned(), true).await.unwrap();
    let named = format!(r#"{{"config_id":"{}","workspace_id":"w-1"}}"#, own.id);
    for kind in ["config_saved", "config_deleted"] {
        let event = tokio::time::timeout(Duration::from_secs(20), events.next()).await.unwrap().unwrap();
        assert_eq!((event.kind, String::from_utf8(event.payload.to_vec()).unwrap()), (kind, named.clone()));
    }
}

#[tokio::test]
async fn a_save_that_fails_leaves_the_stored_secret_with_its_row() {
    let fx = Fixture::new().await;
    let saved = fx.save_with(draft("db"), SECRET).await.unwrap();
    // Twice, so that the second record is replaced too.
    fx.save_with(edit(&saved), "old-password").await.unwrap();
    assert_eq!(fx.records().await.len(), 1);
    fx.sql("CREATE TEMP TRIGGER refused BEFORE UPDATE ON ssh_configs BEGIN SELECT RAISE(ABORT, 'refused'); END", Vec::new()).await;
    let moved = Draft { host: "new.test".to_owned(), ..edit(&saved) };
    assert!(fx.save_with(moved, "password-of-the-new-host").await.is_err());
    assert_eq!(stored(&fx, &saved.id).await.as_deref(), Some("old-password"));
    assert_eq!(fx.records().await.len(), 1, "the record of the failed save stayed");
    fx.sql("DROP TRIGGER refused", Vec::new()).await;
    fx.save_with(edit(&saved), "third").await.unwrap();
    assert_eq!(stored(&fx, &saved.id).await.as_deref(), Some("third"));
    assert_eq!(fx.records().await.len(), 1);
}

#[tokio::test]
async fn a_save_drops_what_was_provided() {
    let fx = Fixture::new().await;
    let never = fx.save(Draft { save_mode: Some(SaveMode::Never), ..draft("never") }).await.unwrap();
    fx.ssh.provide_secret(never.id.clone(), String::new(), Secret::new(SECRET.into())).await.unwrap();
    fx.save(Draft { name: "renamed".to_owned(), ..edit(&never) }).await.unwrap();
    assert_eq!(fx.ssh.held.provided(&never.id), None);
}

#[tokio::test]
async fn a_change_is_announced_though_its_caller_left() {
    let fx = Fixture::new().await;
    let saved = fx.save(draft("db")).await.unwrap();
    let mut events = fx.ssh.hub.subscribe("ssh", None).await.unwrap();
    events.take_snapshot();
    // Each change is begun, waits for this, and loses its caller.
    let hold = fx.ssh.writes.lock().await;
    assert!(fx.ssh.save(draft("other"), Secret::new(Vec::new()), false, false, String::new()).now_or_never().is_none());
    assert!(fx.ssh.duplicate(saved.id.clone(), String::new(), String::new()).now_or_never().is_none());
    let fingerprint = format!("SHA256:{}", "a".repeat(43));
    assert!(fx.ssh.trust_host_key(saved.id.clone(), String::new(), fingerprint).now_or_never().is_none());
    assert!(fx.ssh.delete(saved.id.clone(), String::new(), true).now_or_never().is_none());
    drop(hold);
    let mut kinds = Vec::new();
    for _ in 0..4 {
        kinds.push(tokio::time::timeout(Duration::from_secs(20), events.next()).await.unwrap().unwrap().kind);
    }
    kinds.sort_unstable();
    assert_eq!(kinds, ["config_deleted", "config_duplicated", "config_saved", "host_key_trusted"]);
}

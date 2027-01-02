//! Tests for SSH configuration checks during save: `detach`, held memory secrets, and vault lock.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::errcode::{Code, Error};
use fugue_storage::rusqlite::Connection as Sqlite;

use super::guards::{password_of, stored};
use super::{code, draft, draft_of, global, secret, Fixture, CANARY};
use crate::{Answer, Draft, SaveInput, SaveMode, Scope, Secrets, SshConfigs, TunnelForward};

struct ScriptedSsh {
    answers: Mutex<VecDeque<Result<Scope, Error>>>,
}

impl ScriptedSsh {
    fn new() -> Arc<Self> {
        Arc::new(Self { answers: Mutex::default() })
    }

    fn push(&self, items: impl IntoIterator<Item = Result<Scope, Error>>) {
        self.answers.lock().unwrap_or_else(PoisonError::into_inner).extend(items);
    }
}

impl SshConfigs for ScriptedSsh {
    fn scope(&self, _conn: &Sqlite, _config_id: &str, _workspace_id: &str) -> Result<Scope, Error> {
        self.answers.lock().unwrap_or_else(PoisonError::into_inner).pop_front().unwrap_or_else(|| Ok(global()))
    }

    fn forward<'a>(
        &'a self,
        _config_id: &'a str,
        _workspace_id: &'a str,
        _host: &'a str,
        _port: u16,
    ) -> Answer<'a, Result<TunnelForward, Error>> {
        Box::pin(async { Err(Error::new(Code::SSHConnectFailed, "scripted ssh has no tunnel")) })
    }
}

async fn scripted_fixture() -> (Fixture, Arc<ScriptedSsh>) {
    let ssh = ScriptedSsh::new();
    let f = Fixture::locked(Some(Arc::clone(&ssh) as _));
    f.unlock().await;
    (f, ssh)
}

#[tokio::test]
async fn a_refused_save_in_detach_keeps_the_record_and_stored_secret() {
    let (f, ssh) = scripted_fixture().await;
    let c = f.save(draft("shop"), CANARY).await.unwrap();
    ssh.push([Ok(global()), Err(Error::new(Code::SSHNotFound, "gone")), Err(Error::new(Code::SSHNotFound, "gone"))]);
    let mut moved = draft_of(&c);
    moved.settings.ssh_config_id = "ssh-vanishing".to_owned();
    assert_eq!(code(f.save(moved, "new-pw").await), Code::DatabaseInvalidConnection);

    let after = f.db.get(&c.id, "").await.unwrap();
    assert!(after.settings.ssh_config_id.is_empty());
    assert!(after.has_password);
    assert_eq!(password_of(&f, &c.id).await, Some(CANARY.as_bytes().to_vec()));
    assert_eq!(stored(&f).await, 1);
}

#[tokio::test]
async fn a_refused_save_keeps_until_restart_and_provided_secrets() {
    let (f, ssh) = scripted_fixture().await;

    let until = f.save(Draft { save_mode: Some(SaveMode::UntilRestart), ..draft("kept") }, CANARY).await.unwrap();
    ssh.push([Ok(global()), Err(Error::new(Code::SSHNotFound, "gone"))]);
    let mut moved = draft_of(&until);
    moved.settings.ssh_config_id = "ssh-vanishing".to_owned();
    assert_eq!(code(f.save(moved, "new-pw").await), Code::DatabaseInvalidConnection);
    let after = f.db.get(&until.id, "").await.unwrap();
    assert!(after.settings.ssh_config_id.is_empty());
    assert!(after.has_password);
    assert_eq!(password_of(&f, &until.id).await, Some(CANARY.as_bytes().to_vec()));

    // A committed move keeps the new password that `apply` stores.
    ssh.push([Ok(global()), Ok(global())]);
    let mut moved_ok = draft_of(&until);
    moved_ok.settings.ssh_config_id = "ssh-ok".to_owned();
    let ok = f.save(moved_ok, "new-pw").await.unwrap();
    assert!(ok.has_password);
    assert_eq!(password_of(&f, &until.id).await, Some(b"new-pw".to_vec()));

    let never = f.save(Draft { save_mode: Some(SaveMode::Never), ..draft("asked") }, "").await.unwrap();
    f.db.provide_secret(&never.id, "", Secrets { password: secret(CANARY), ..Secrets::default() }, None).await.unwrap();
    ssh.push([Ok(global()), Err(Error::new(Code::SSHNotFound, "gone"))]);
    let mut moved_never = draft_of(&never);
    moved_never.settings.ssh_config_id = "ssh-vanishing".to_owned();
    assert_eq!(code(f.db.save(SaveInput { draft: moved_never, ..SaveInput::default() }).await), Code::DatabaseInvalidConnection);
    let after_never = f.db.get(&never.id, "").await.unwrap();
    assert!(after_never.settings.ssh_config_id.is_empty());
    assert_eq!(password_of(&f, &never.id).await, Some(CANARY.as_bytes().to_vec()));
}

#[tokio::test]
async fn a_vault_lock_from_ssh_answers_vault_is_locked() {
    let (f, ssh) = scripted_fixture().await;
    let mut d = draft("locked");
    d.settings.ssh_config_id = "ssh-locked".to_owned();

    ssh.push([Err(Error::new(Code::FailedPrecondition, "foreign ssh lock host"))]);
    let err = f.save(d.clone(), "").await.err().unwrap();
    assert_eq!(err.code(), Code::FailedPrecondition);
    let text = err.to_string();
    assert!(text.contains("vault is locked"), "{text}");
    assert!(!text.contains("foreign") && !text.contains("host") && !text.contains("check ssh configuration failed"), "{text}");

    ssh.push([Err(Error::new(Code::Unavailable, "foreign ssh host"))]);
    let other = f.save(d, "").await.err().unwrap();
    assert_eq!(other.code(), Code::Unavailable);
    let other_text = other.to_string();
    assert!(other_text.contains("check ssh configuration failed"), "{other_text}");
    assert!(!other_text.contains("foreign") && !other_text.contains("host"), "{other_text}");
}

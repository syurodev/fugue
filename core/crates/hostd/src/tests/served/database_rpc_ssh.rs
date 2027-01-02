//! SSH configuration tunneling tests for `DatabaseService` over the served router.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use fugue_database::{Auth, Database, Draft, Engine, Parts, SaveInput, SaveMode, ScopeKind, Secrets, Settings};
use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::errcode::Code;
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_proto::generated::fugue::ssh::v1 as sshpb;
use fugue_proto::generated::fugue::vault::v1 as vaultpb;
use fugue_rpc::CallError;
use fugue_secretstore::SecretStore;
use fugue_storage::db_error;

use super::{connection, refusal, save, saved, started, Client, CANARY, DEADLINE};

async fn save_ssh(app: &Client, name: &str, host: &str, user: &str, workspace_id: &str) -> sshpb::SshConfig {
    let scope_kind =
        if workspace_id.is_empty() { sshpb::SshScopeKind::SSH_SCOPE_KIND_GLOBAL } else { sshpb::SshScopeKind::SSH_SCOPE_KIND_WORKSPACE };
    let config = sshpb::SshConfig {
        name: name.to_owned(),
        host: host.to_owned(),
        user: user.to_owned(),
        auth: sshpb::SshAuth::SSH_AUTH_AGENT.into(),
        save_mode: sshpb::SshSaveMode::SSH_SAVE_MODE_NEVER.into(),
        scope_kind: scope_kind.into(),
        workspace_id: workspace_id.to_owned(),
        ..Default::default()
    };
    let req = sshpb::SaveRequest { config: config.into(), ..Default::default() };
    let res: sshpb::SaveResponse = app.0.unary("/fugue.ssh.v1.SshConfigService/Save", req, Some(DEADLINE)).await.unwrap();
    res.config.into_option().unwrap()
}

async fn delete_ssh(app: &Client, id: &str, confirm: bool) -> sshpb::DeleteResponse {
    let req = sshpb::DeleteRequest { id: id.to_owned(), confirm, ..Default::default() };
    app.0.unary("/fugue.ssh.v1.SshConfigService/Delete", req, Some(DEADLINE)).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn ssh_configurations_obey_scope_secrets_usage_and_vault_lock() {
    let (host, app) = started().await;
    let mut errors = Vec::new();
    let g1 = save_ssh(&app, "g1-name", "g1.ssh.test", "g1user", "").await;
    let g2 = save_ssh(&app, "g2-name", "g2.ssh.test", "g2user", "").await;
    let w1 = save_ssh(&app, "secret-w1-name", "secret-w1.host.test", "secret-w1-user", "ws-1").await;
    let w2 = save_ssh(&app, "secret-w2-name", "secret-w2.host.test", "secret-w2-user", "ws-2").await;

    let with_ssh = |name: &str, ws: &str, ssh_id: &str| pb::DbConnection {
        ssh_config_id: ssh_id.to_owned(),
        scope_kind: if ws.is_empty() { pb::DbScopeKind::DB_SCOPE_KIND_GLOBAL } else { pb::DbScopeKind::DB_SCOPE_KIND_WORKSPACE }.into(),
        workspace_id: ws.to_owned(),
        ..connection(name)
    };
    let global_conn = saved(&app, save(with_ssh("global-db", "", &g1.id), CANARY)).await.unwrap();
    assert!(global_conn.has_password);
    assert_eq!(global_conn.ssh_config_id, g1.id);
    saved(&app, save(with_ssh("ws1-db", "ws-1", &w1.id), "")).await.unwrap();
    saved(&app, save(with_ssh("ws1-global-db", "ws-1", &g1.id), "")).await.unwrap();

    let bad_global = refusal(saved(&app, save(with_ssh("bad-g", "", &w1.id), "")).await);
    assert_eq!(bad_global.0, "invalid_argument");
    errors.push(bad_global.1);

    let other_ws = refusal(saved(&app, save(with_ssh("bad-w", "ws-1", &w2.id), "")).await);
    let unknown = refusal(saved(&app, save(with_ssh("bad-u", "ws-1", "unknown-ssh-id"), "")).await);
    assert_eq!(other_ws, unknown);
    assert_eq!(other_ws.0, "invalid_argument");
    errors.push(other_ws.1);

    let moved = pb::DbConnection { id: global_conn.id.clone(), ssh_config_id: g2.id.clone(), ..global_conn.clone() };
    let moved = saved(&app, save(moved, "")).await.unwrap();
    assert!(!moved.has_password && moved.ssh_config_id == g2.id);

    let unconfirmed = delete_ssh(&app, &g2.id, false).await;
    assert!(!unconfirmed.deleted);
    assert_eq!(unconfirmed.users.len(), 1);
    assert_eq!(
        (unconfirmed.users[0].kind.as_str(), unconfirmed.users[0].id.as_str(), unconfirmed.users[0].name.as_str()),
        ("database_connection", global_conn.id.as_str(), "global-db")
    );
    let confirmed = delete_ssh(&app, &g2.id, true).await;
    assert!(confirmed.deleted);
    let get = pb::GetConnectionRequest { id: global_conn.id.clone(), ..Default::default() };
    let kept: Result<pb::GetConnectionResponse, CallError> =
        app.0.unary("/fugue.database.v1.DatabaseService/GetConnection", get, Some(DEADLINE)).await;
    assert_eq!(kept.unwrap().connection.into_option().unwrap().ssh_config_id, g2.id);

    app.lock(vaultpb::LockRequest::default()).await.unwrap();
    let locked = refusal(saved(&app, save(with_ssh("locked-db", "", &g1.id), "")).await);
    assert_eq!(locked.0, "failed_precondition");
    errors.push(locked.1);

    let combined = format!("{}\n{}", errors.join("\n"), host.log());
    for needle in ["secret-w1-name", "secret-w1.host.test", "secret-w1-user", "secret-w2-name", "secret-w2.host.test", "secret-w2-user"] {
        assert!(!combined.contains(needle), "leaked {needle}");
    }
    host.stop().await;
}

struct DeleteDuringSave {
    ssh: Arc<crate::services::ssh::SshConfigs>,
    config_id: String,
    fired: AtomicBool,
    deleted: Mutex<Option<(bool, usize)>>,
}

impl fugue_database::Host for DeleteDuringSave {
    fn secrets_changed(&self) -> fugue_database::Answer<'_, ()> {
        let ssh = Arc::clone(&self.ssh);
        let id = self.config_id.clone();
        let first = !self.fired.swap(true, Ordering::SeqCst);
        Box::pin(async move {
            if first {
                let res = ssh.delete(id, String::new(), false).await.unwrap();
                *self.deleted.lock().unwrap() = Some((res.deleted, res.users.len()));
            }
        })
    }
    fn secrets_held(&self, _: Vec<Secret<Vec<u8>>>) -> fugue_database::Answer<'_, ()> {
        Box::pin(async {})
    }
    fn warn(&self, _: &'static str, _: Code) {}
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ssh_delete_racing_a_save_cannot_commit_an_uncounted_connection() {
    let (host, app) = started().await;
    let cfg = save_ssh(&app, "race-ssh", "race.ssh.test", "deploy", "").await;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    let secrets = SecretStore::new(Arc::clone(&host.core.store), host.core.vault.clone(), Arc::clone(&clock), ids.clone());
    let hook = Arc::new(DeleteDuringSave {
        ssh: Arc::clone(&host.core.ssh),
        config_id: cfg.id.clone(),
        fired: AtomicBool::new(false),
        deleted: Mutex::default(),
    });
    let db = Database::new(Parts {
        store: Arc::clone(&host.core.store),
        vault: host.core.vault.clone(),
        secrets,
        clock,
        ids,
        random: Arc::new(fugue_platform::ids::OsRandom),
        ssh: Some(host.core.ssh.for_database()),
        host: hook.clone(),
        home: std::path::PathBuf::new(),
    });
    let input = SaveInput {
        draft: Draft {
            settings: Settings {
                name: "race-db".to_owned(),
                host: "db.example".to_owned(),
                user: "app".to_owned(),
                env_label: "dev".to_owned(),
                ssh_config_id: cfg.id.clone(),
                ..Settings::default()
            },
            engine: Some(Engine::Postgres),
            auth: Some(Auth::UserPassword),
            save_mode: Some(SaveMode::Forever),
            scope_kind: Some(ScopeKind::Global),
            ..Draft::default()
        },
        secrets: Secrets { password: Secret::new(CANARY.as_bytes().to_vec()), ..Secrets::default() },
        ..SaveInput::default()
    };
    let err = db.save(input).await.err().unwrap();
    assert_eq!(err.code(), Code::DatabaseInvalidConnection);
    assert_eq!(*hook.deleted.lock().unwrap(), Some((true, 0)));
    let count = |sql: &'static str| {
        host.core.store.call(move |conn| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).map_err(|e| db_error("count", e)))
    };
    assert_eq!(count("SELECT COUNT(*) FROM database_connections").await.unwrap(), 0);
    assert_eq!(count("SELECT COUNT(*) FROM secret_records").await.unwrap(), 0);
    db.close().await;
    host.stop().await;
}

//! Confirmation before an SSH change redirects database connections, over the served router.

use fugue_proto::generated::fugue::database::v1 as dbpb;
use fugue_proto::generated::fugue::ssh::v1 as pb;
use fugue_proto::generated::fugue::vault::v1 as vaultpb;
use fugue_rpc::CallError;
use fugue_storage::db_error;
use futures::FutureExt;

use super::{config, Host, Setup, DEADLINE, SECRET};

async fn raw_save(app: &super::Client, cfg: pb::SshConfig, secret: &str, confirm: bool, ws: &str) -> Result<pb::SaveResponse, CallError> {
    let req = pb::SaveRequest {
        config: cfg.into(),
        secret: secret.as_bytes().to_vec(),
        confirm,
        workspace_id: ws.to_owned(),
        ..Default::default()
    };
    app.ssh_save(req).await
}

async fn save_db(app: &super::Client, name: &str, ws: &str, ssh_id: &str) -> dbpb::DbConnection {
    let conn = dbpb::DbConnection {
        name: name.to_owned(),
        engine: dbpb::DbEngine::DB_ENGINE_POSTGRES.into(),
        host: "localhost".to_owned(),
        user: "app".to_owned(),
        env_label: "prod".to_owned(),
        auth: dbpb::DbAuth::DB_AUTH_USER_PASSWORD.into(),
        save_mode: dbpb::DbSaveMode::DB_SAVE_MODE_FOREVER.into(),
        scope_kind: if ws.is_empty() { dbpb::DbScopeKind::DB_SCOPE_KIND_GLOBAL } else { dbpb::DbScopeKind::DB_SCOPE_KIND_WORKSPACE }.into(),
        workspace_id: ws.to_owned(),
        ssh_config_id: ssh_id.to_owned(),
        ..Default::default()
    };
    let req = dbpb::SaveConnectionRequest { connection: conn.into(), password: SECRET.as_bytes().to_vec(), ..Default::default() };
    let res: dbpb::SaveConnectionResponse =
        app.0.unary("/fugue.database.v1.DatabaseService/SaveConnection", req, Some(DEADLINE)).await.unwrap();
    res.connection.into_option().unwrap()
}

async fn get_db(app: &super::Client, id: &str, ws: &str) -> dbpb::DbConnection {
    let req = dbpb::GetConnectionRequest { id: id.to_owned(), workspace_id: ws.to_owned(), ..Default::default() };
    let res: dbpb::GetConnectionResponse =
        app.0.unary("/fugue.database.v1.DatabaseService/GetConnection", req, Some(DEADLINE)).await.unwrap();
    res.connection.into_option().unwrap()
}

async fn count_secrets(host: &Host) -> i64 {
    host.core
        .store
        .call(|conn| conn.query_row("SELECT COUNT(*) FROM secret_records", [], |r| r.get::<_, i64>(0)).map_err(|e| db_error("count", e)))
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_redirect_asks_and_non_redirects_or_unused_save_directly() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;

    let bastion = raw_save(&app, config("bastion", pb::SshSaveMode::SSH_SAVE_MODE_FOREVER), SECRET, false, "").await.unwrap();
    let bastion = bastion.config.into_option().unwrap();
    let other_jump = raw_save(&app, config("bastion-2", pb::SshSaveMode::SSH_SAVE_MODE_FOREVER), SECRET, false, "").await.unwrap();
    let other_jump = other_jump.config.into_option().unwrap();
    let target = pb::SshConfig { proxy_jump_id: bastion.id.clone(), ..config("target", pb::SshSaveMode::SSH_SAVE_MODE_FOREVER) };
    let target = raw_save(&app, target, SECRET, false, "").await.unwrap().config.into_option().unwrap();

    // No database user yet: changing host, port, user and jump saves without asking.
    let edited = pb::SshConfig { host: "b.test".to_owned(), port: 2222, user: "u2".to_owned(), proxy_jump_id: String::new(), ..target };
    let target = raw_save(&app, edited, "", false, "").await.unwrap();
    assert!(!target.confirmation_required);
    let target = target.config.into_option().unwrap();

    // Attach a DB connection and restore proxy_jump_id = bastion (with confirm = true).
    let db = save_db(&app, "prod-db", "", &target.id).await;
    let with_jump = pb::SshConfig { proxy_jump_id: bastion.id.clone(), ..target.clone() };
    let target = raw_save(&app, with_jump, "", true, "").await.unwrap().config.into_option().unwrap();

    // Each of host, port, user, proxy_jump_id asks.
    for change in [
        pb::SshConfig { host: "evil.test".to_owned(), ..target.clone() },
        pb::SshConfig { port: 2200, ..target.clone() },
        pb::SshConfig { user: "other".to_owned(), ..target.clone() },
        pb::SshConfig { proxy_jump_id: other_jump.id.clone(), ..target.clone() },
    ] {
        let res = raw_save(&app, change, "", false, "").await.unwrap();
        assert!(res.confirmation_required && !res.config.is_set() && res.hidden_users == 0);
        assert_eq!(res.users.len(), 1);
        assert_eq!(
            (res.users[0].kind.as_str(), res.users[0].id.as_str(), res.users[0].name.as_str()),
            ("database_connection", db.id.as_str(), "prod-db")
        );
    }

    // Rename and new secret do not ask.
    let renamed = pb::SshConfig { name: "target-renamed".to_owned(), ..target.clone() };
    let res = raw_save(&app, renamed, "new-ssh-secret", false, "").await.unwrap();
    assert!(!res.confirmation_required && res.config.is_set());

    // Changing the jump (bastion) lists the DB connection behind target for both Save and Delete.
    let bastion_change = pb::SshConfig { host: "jump2.test".to_owned(), ..bastion.clone() };
    let save_res = raw_save(&app, bastion_change, "", false, "").await.unwrap();
    assert!(save_res.confirmation_required && save_res.hidden_users == 0);
    assert_eq!(save_res.users.len(), 1);
    assert_eq!(save_res.users[0].id, db.id);

    let del_res = app.ssh_delete(pb::DeleteRequest { id: bastion.id.clone(), ..Default::default() }).await.unwrap();
    assert!(!del_res.deleted && del_res.hidden_users == 0);
    let kinds_ids: Vec<(&str, &str)> = del_res.users.iter().map(|u| (u.kind.as_str(), u.id.as_str())).collect();
    assert!(kinds_ids.contains(&("ssh_config", target.id.as_str())), "{kinds_ids:?}");
    assert!(kinds_ids.contains(&("database_connection", db.id.as_str())), "{kinds_ids:?}");

    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn held_save_changes_nothing_confirmed_keeps_db_password_hidden_and_locked() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;

    let saved = raw_save(&app, config("shared", pb::SshSaveMode::SSH_SAVE_MODE_FOREVER), SECRET, false, "").await.unwrap();
    let cfg = saved.config.into_option().unwrap();
    let fp = format!("SHA256:{}", "a".repeat(43));
    let cfg = app.ssh_trust(pb::TrustHostKeyRequest { id: cfg.id.clone(), fingerprint: fp.clone(), ..Default::default() }).await.unwrap();
    let cfg = cfg.config.into_option().unwrap();
    let db_ws1 = save_db(&app, "ws1-db", "ws-1", &cfg.id).await;
    let _db_ws2 = save_db(&app, "ws2-secret-db", "ws-2", &cfg.id).await;
    let secrets_before = count_secrets(&host).await;

    let mut events = host.core.hub.subscribe("ssh", None).await.unwrap();
    let _ = events.take_snapshot();

    // Held save: ws-1 sees only its own connection; ws-2 is counted in hidden_users, never named.
    let moved = pb::SshConfig { host: "redirected.test".to_owned(), ..cfg.clone() };
    let held = raw_save(&app, moved.clone(), "other-secret", false, "ws-1").await.unwrap();
    assert!(held.confirmation_required && !held.config.is_set() && held.hidden_users == 1);
    assert_eq!(held.users.len(), 1);
    assert_eq!(held.users[0].id, db_ws1.id);
    assert!(!format!("{held:?}").contains("ws2-secret-db"));

    // Nothing changed: row, trusted host key, secret count, and events.
    let after_held = app.ssh_get(pb::GetRequest { id: cfg.id.clone(), ..Default::default() }).await.unwrap().config.into_option().unwrap();
    assert_eq!(after_held.host, "host.test");
    assert_eq!(after_held.trusted_host_keys, [fp]);
    assert!(after_held.has_secret);
    assert_eq!(count_secrets(&host).await, secrets_before);
    assert!(events.next().now_or_never().is_none(), "held save emitted an event");

    // Confirmed save applies and leaves the database password untouched.
    let applied = raw_save(&app, moved.clone(), "", true, "ws-1").await.unwrap();
    assert!(!applied.confirmation_required);
    assert_eq!(applied.config.into_option().unwrap().host, "redirected.test");
    assert!(get_db(&app, &db_ws1.id, "ws-1").await.has_password);

    // Locked vault refuses instead of returning confirmation or connection names.
    app.lock(vaultpb::LockRequest::default()).await.unwrap();
    let locked = raw_save(&app, pb::SshConfig { host: "locked.test".to_owned(), ..cfg }, "", false, "ws-1").await.err().unwrap();
    assert_eq!(locked.code, "failed_precondition");

    host.stop().await;
}

//! Tests for pool Rules 1–5: per-call access/vault checks, vault lock & relock safety,
//! save/delete/detach pool close & open-save race, connection return discipline, and SSH forwarding.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio::net::TcpListener;
use tokio::sync::Notify;

use super::fake_pg::{FakePg, FakePgConfig};
use super::{code, draft, draft_of, global, secret, workspace, Fixture, CANARY};
use crate::{Answer, Auth, Draft, SaveInput, SaveMode, Scope, ScopeKind, SshConfigs, SslChoice, SslMode, TunnelForward};

const CANARY_MOVED: &str = "canary-value-a71d";
const CANARY_OLD: &str = "canary-value-b82e";
const CANARY_NEXT: &str = "canary-value-c93f";

struct CountingSsh {
    target: SocketAddr,
    scopes: Mutex<Vec<String>>,
    forward_calls: AtomicUsize,
    active_forwards: Arc<AtomicUsize>,
    fail_code: Mutex<Option<Code>>,
    fail_left: AtomicUsize,
}

impl CountingSsh {
    fn new(target: SocketAddr) -> Arc<Self> {
        Arc::new(Self {
            target,
            scopes: Mutex::default(),
            forward_calls: AtomicUsize::new(0),
            active_forwards: Arc::new(AtomicUsize::new(0)),
            fail_code: Mutex::new(None),
            fail_left: AtomicUsize::new(0),
        })
    }
}

struct ForwardGuard(Arc<AtomicUsize>);
impl Drop for ForwardGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl SshConfigs for CountingSsh {
    fn scope(&self, _conn: &fugue_storage::rusqlite::Connection, config_id: &str, workspace_id: &str) -> Result<Scope, Error> {
        match config_id {
            "ssh-global" => Ok(global()),
            "ssh-w1" if workspace_id == "w1" => Ok(workspace("w1")),
            _ => Err(Error::new(Code::SSHNotFound, "no such configuration")),
        }
    }

    fn forward<'a>(
        &'a self,
        _config_id: &'a str,
        workspace_id: &'a str,
        _host: &'a str,
        _port: u16,
    ) -> Answer<'a, Result<TunnelForward, Error>> {
        self.forward_calls.fetch_add(1, Ordering::SeqCst);
        self.scopes.lock().unwrap().push(workspace_id.to_owned());
        if let Some(fail) = *self.fail_code.lock().unwrap() {
            if self.fail_left.load(Ordering::SeqCst) > 0 {
                self.fail_left.fetch_sub(1, Ordering::SeqCst);
                return Box::pin(async move { Err(Error::new(fail, "ssh failed")) });
            }
        }
        let target = self.target;
        let active = Arc::clone(&self.active_forwards);
        Box::pin(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let accepted_once = Arc::new(AtomicBool::new(false));
            let accepted_check = Arc::clone(&accepted_once);
            tokio::spawn(async move {
                if let Ok((mut client, _)) = listener.accept().await {
                    assert!(!accepted_check.swap(true, Ordering::SeqCst), "forward address dialled twice");
                    if let Ok(mut server) = tokio::net::TcpStream::connect(target).await {
                        let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
                    }
                }
            });
            active.fetch_add(1, Ordering::SeqCst);
            Ok(TunnelForward::new(addr, ForwardGuard(active)))
        })
    }
}

async fn fixture_with_ssh(ssh: Arc<dyn SshConfigs>) -> Fixture {
    let f = Fixture::locked(Some(ssh));
    f.unlock().await;
    f
}

fn pg_draft(name: &str, port: u16) -> Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d.auth = Some(Auth::None);
    d.save_mode = Some(SaveMode::Never);
    d
}

#[tokio::test]
async fn rule1_checks_vault_and_workspace_on_every_call() {
    let pg = FakePg::start(FakePgConfig { databases: vec![b"alpha".to_vec()], ..Default::default() }).await;
    let f = Fixture::new().await;
    let mut d = pg_draft("ws-only", pg.addr.port());
    d.scope_kind = Some(ScopeKind::Workspace);
    d.workspace_id = "w1".to_owned();
    let c = f.save(d, "").await.unwrap();

    // First call opens the pool in w1.
    assert_eq!(f.db.list_databases(&c.id, "w1").await.unwrap(), vec!["alpha"]);
    // Another workspace must be refused even though the pool is already open.
    assert_eq!(code(f.db.list_databases(&c.id, "w2").await), Code::DatabaseNotFound);
    assert_eq!(code(f.db.acquire(&c.id, "w2").await), Code::DatabaseNotFound);
    // Locking the vault must refuse subsequent calls immediately.
    f.vault.lock();
    assert_eq!(code(f.db.list_databases(&c.id, "w1").await), Code::FailedPrecondition);
    assert_eq!(code(f.db.acquire(&c.id, "w1").await), Code::FailedPrecondition);
}

#[tokio::test]
async fn rule2_vault_lock_closes_pools_and_relock_never_hands_out_stale_open() {
    let pg = FakePg::start(FakePgConfig { databases: vec![b"one".to_vec()], ..Default::default() }).await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("lock-me", pg.addr.port()), "").await.unwrap();

    // Open a pool and confirm reuse.
    assert_eq!(f.db.list_databases(&c.id, "").await.unwrap(), vec!["one"]);
    assert_eq!(pg.connects.load(Ordering::SeqCst), 1);

    // Lock then unlock before any actor turn runs: next call must NOT reuse the old connection.
    let vault = f.vault.clone();
    vault.lock();
    f.unlock().await;
    assert_eq!(f.db.list_databases(&c.id, "").await.unwrap(), vec!["one"]);
    assert_eq!(pg.connects.load(Ordering::SeqCst), 2, "stale connection must never be handed out after lock+unlock");

    // Lock+unlock during open_pool must refuse the in-flight open and drop its connection.
    let c2 = f.save(pg_draft("relock-open", pg.addr.port()), "").await.unwrap();
    let v2 = f.vault.clone();
    *f.db.pool_open_hook.lock().await = Some(Box::new(move || {
        v2.lock();
        super::unlock_elsewhere(&v2);
    }));
    let err = f.db.acquire(&c2.id, "").await;
    assert_eq!(code(err), Code::FailedPrecondition, "open started before lock+unlock must be refused");

    // Vault lock cancels a running slow query immediately.
    let slow_pg = FakePg::start(FakePgConfig { query_delay: Some(Duration::from_secs(30)), ..Default::default() }).await;
    let c3 = f.save(pg_draft("slow-lock", slow_pg.addr.port()), "").await.unwrap();
    let db = Arc::clone(&f.db);
    let cid = c3.id.clone();
    let running = tokio::spawn(async move { db.list_databases(&cid, "").await });
    tokio::time::sleep(Duration::from_millis(80)).await;
    f.vault.lock();
    let res = tokio::time::timeout(Duration::from_secs(2), running).await.unwrap().unwrap();
    assert_eq!(code(res), Code::FailedPrecondition);
}

#[tokio::test(flavor = "multi_thread")]
async fn rule3_save_delete_detach_close_pool_and_open_save_race_fails() {
    let pg = FakePg::start(FakePgConfig {
        auth: super::fake_pg::AuthBehavior::Md5 { user: "app".to_owned(), password: CANARY.to_owned() },
        databases: vec![b"db1".to_vec()],
        ..Default::default()
    })
    .await;
    let f = Fixture::new().await;
    let mut d = pg_draft("race-conn", pg.addr.port());
    d.auth = Some(Auth::UserPassword);
    d.save_mode = Some(SaveMode::Forever);
    let c = f.save(d, CANARY).await.unwrap();

    // Open pool and verify reuse.
    assert_eq!(f.db.list_databases(&c.id, "").await.unwrap(), vec!["db1"]);
    assert_eq!(pg.connects.load(Ordering::SeqCst), 1);

    // Save (non-moving rename) closes the pool.
    let mut renamed = draft_of(&c);
    renamed.settings.name = "race-conn-renamed".to_owned();
    let c = f.db.save(SaveInput { draft: renamed, ..Default::default() }).await.unwrap();
    assert_eq!(f.db.list_databases(&c.id, "").await.unwrap(), vec!["db1"]);
    assert_eq!(pg.connects.load(Ordering::SeqCst), 2, "save must close open pool");

    // Detach (moving endpoint) closes the pool.
    let pg2 = FakePg::start(FakePgConfig {
        auth: super::fake_pg::AuthBehavior::Md5 { user: "app".to_owned(), password: CANARY_MOVED.to_owned() },
        databases: vec![b"db2".to_vec()],
        ..Default::default()
    })
    .await;
    let mut moved = draft_of(&c);
    moved.port = u32::from(pg2.addr.port());
    let c = f.save(moved, CANARY_MOVED).await.unwrap();
    assert_eq!(f.db.list_databases(&c.id, "").await.unwrap(), vec!["db2"]);

    // Delete closes the pool and removes the connection.
    f.db.delete(c.id.clone(), String::new()).await.unwrap();
    assert_eq!(code(f.db.list_databases(&c.id, "").await), Code::DatabaseNotFound);

    // Save racing open: hook updates the record and rotates the secret after open_pool read the old record.
    let pg3 = FakePg::start(FakePgConfig {
        auth: super::fake_pg::AuthBehavior::Md5 { user: "app".to_owned(), password: CANARY_OLD.to_owned() },
        databases: vec![b"db3".to_vec()],
        ..Default::default()
    })
    .await;
    let mut d3 = pg_draft("open-race", pg3.addr.port());
    d3.auth = Some(Auth::UserPassword);
    d3.save_mode = Some(SaveMode::Forever);
    let c3 = f.save(d3, CANARY_OLD).await.unwrap();
    let db_for_save = Arc::clone(&f.db);
    let c3_for_save = c3.clone();
    let saved_done = Arc::new(Notify::new());
    let notify_save = Arc::clone(&saved_done);
    *f.db.pool_open_hook.lock().await = Some(Box::new(move || {
        let mut update = draft_of(&c3_for_save);
        update.settings.comment = "changed-during-open".to_owned();
        let handle = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(db_for_save.save(SaveInput {
                draft: update,
                secrets: crate::Secrets { password: secret(CANARY_NEXT), ..Default::default() },
                ..Default::default()
            }))
            .unwrap();
        });
        handle.join().unwrap();
        notify_save.notify_one();
    }));
    let res = f.db.acquire(&c3.id, "").await;
    assert!(matches!(code(res), Code::FailedPrecondition | Code::Unavailable), "stale open racing a save must not publish");
    saved_done.notified().await;
    // The next acquire sees the updated record and succeeds cleanly (using a fresh MD5 server with CANARY_NEXT).
    let pg4 = FakePg::start(FakePgConfig {
        auth: super::fake_pg::AuthBehavior::Md5 { user: "app".to_owned(), password: CANARY_NEXT.to_owned() },
        databases: vec![b"db4".to_vec()],
        ..Default::default()
    })
    .await;
    let mut to_pg4 = draft_of(&f.db.get(&c3.id, "").await.unwrap());
    to_pg4.port = u32::from(pg4.addr.port());
    let c4 = f.save(to_pg4, CANARY_NEXT).await.unwrap();
    let lease = f.db.acquire(&c4.id, "").await.unwrap();
    drop(lease);
}

#[tokio::test]
async fn rule4_returns_only_when_ready_and_drops_on_error_or_cancel() {
    let pg = FakePg::start(FakePgConfig { databases: vec![b"okdb".to_vec()], ..Default::default() }).await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("reuse-pg", pg.addr.port()), "").await.unwrap();
    assert_eq!(f.db.list_databases(&c.id, "").await.unwrap(), vec!["okdb"]);
    assert_eq!(f.db.list_databases(&c.id, "").await.unwrap(), vec!["okdb"]);
    assert_eq!(pg.connects.load(Ordering::SeqCst), 1, "ready connection must be reused");

    // Failed query drops the connection instead of returning it.
    let err_pg = FakePg::start(FakePgConfig { raw_query_err: Some(("42501".to_owned(), "denied".to_owned())), ..Default::default() }).await;
    let c_err = f.save(pg_draft("err-drop", err_pg.addr.port()), "").await.unwrap();
    assert_eq!(code(f.db.list_databases(&c_err.id, "").await), Code::DatabaseUnreachable);
    assert_eq!(code(f.db.list_databases(&c_err.id, "").await), Code::DatabaseUnreachable);
    assert_eq!(err_pg.connects.load(Ordering::SeqCst), 2, "failed call must drop connection");

    // Cancelled/timed-out listing drops the connection.
    let slow = FakePg::start(FakePgConfig { query_delay: Some(Duration::from_secs(30)), ..Default::default() }).await;
    let c_slow = f.save(pg_draft("cancel-drop", slow.addr.port()), "").await.unwrap();
    let db = Arc::clone(&f.db);
    let cid = c_slow.id.clone();
    let task = tokio::spawn(async move { db.list_databases(&cid, "").await });
    tokio::time::sleep(Duration::from_millis(60)).await;
    task.abort();
    let _ = task.await;
    let next = tokio::spawn({
        let (db, cid) = (Arc::clone(&f.db), c_slow.id.clone());
        async move { db.list_databases(&cid, "").await }
    });
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(slow.connects.load(Ordering::SeqCst), 2, "aborted call must not return its connection");
    next.abort();
}

#[tokio::test]
async fn rule5_each_conn_owns_forward_in_connection_scope_and_retries_only_retryable() {
    let pg = FakePg::start(FakePgConfig { databases: vec![b"tunneled".to_vec()], ..Default::default() }).await;
    let ssh = CountingSsh::new(pg.addr);
    let f = fixture_with_ssh(Arc::clone(&ssh) as Arc<dyn SshConfigs>).await;

    let mut d = pg_draft("global-ssh-db", pg.addr.port());
    d.settings.ssh_config_id = "ssh-global".to_owned();
    let c = f.save(d, "").await.unwrap();

    // Retryable error (SSHConnectFailed) is retried up to 3 attempts; 2 failures then success passes.
    *ssh.fail_code.lock().unwrap() = Some(Code::SSHConnectFailed);
    ssh.fail_left.store(2, Ordering::SeqCst);
    // Caller is workspace "w1", connection is Global (""). Forward must receive "".
    let names = tokio::time::timeout(Duration::from_secs(10), f.db.list_databases(&c.id, "w1")).await.unwrap().unwrap();
    assert_eq!(names, vec!["tunneled"]);
    assert_eq!(ssh.forward_calls.load(Ordering::SeqCst), 3);
    assert!(ssh.scopes.lock().unwrap().iter().all(String::is_empty), "forward must use connection scope, not caller's");
    assert_eq!(ssh.active_forwards.load(Ordering::SeqCst), 1, "pooled connection owns its TunnelForward");

    // Non-retryable error (SSHHostKeyUnknown) is NOT retried.
    let c2 = f.save(pg_draft("global-ssh-noretry", pg.addr.port()), "").await.unwrap();
    let mut d2 = draft_of(&c2);
    d2.settings.ssh_config_id = "ssh-global".to_owned();
    let c2 = f.db.save(SaveInput { draft: d2, ..Default::default() }).await.unwrap();
    ssh.forward_calls.store(0, Ordering::SeqCst);
    *ssh.fail_code.lock().unwrap() = Some(Code::SSHHostKeyUnknown);
    ssh.fail_left.store(5, Ordering::SeqCst);
    assert_eq!(code(f.db.list_databases(&c2.id, "w1").await), Code::DatabaseTunnelFailed);
    assert_eq!(ssh.forward_calls.load(Ordering::SeqCst), 1, "host key failure must not retry");

    // Closing the database drops every pool and releases every forward.
    f.db.close().await;
    assert_eq!(ssh.active_forwards.load(Ordering::SeqCst), 0);
}

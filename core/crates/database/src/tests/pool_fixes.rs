//! Regression tests for PR #778 review findings (Items 1–5, 7, 8).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::clock::FakeClock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_secretstore::SecretStore;
use fugue_storage::Store;
use fugue_vault::Vault;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::fake_pg::{FakePg, FakePgConfig};
use super::{code, draft, draft_of, global, secret, Fixture, MemoryKeyring, Recorder, CANARY};
use crate::{
    Answer, Auth, Database, Draft, Engine, Parts, SaveInput, SaveMode, Scope, SshConfigs, SslChoice, SslMode, TestInput, TestStep,
    TunnelForward, CONNECT_TIMEOUT,
};

struct SocketGuard(Arc<AtomicUsize>);
impl Drop for SocketGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct MiniServer {
    addr: SocketAddr,
    connects: Arc<AtomicUsize>,
    open_sockets: Arc<AtomicUsize>,
    max_open_sockets: Arc<AtomicUsize>,
    task: JoinHandle<()>,
}

impl Drop for MiniServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn pg_write(s: &mut TcpStream, tag: u8, body: &[u8]) {
    let mut hdr = [0u8; 5];
    hdr[0] = tag;
    hdr[1..].copy_from_slice(&u32::try_from(body.len() + 4).unwrap().to_be_bytes());
    let _ = s.write_all(&hdr).await;
    let _ = s.write_all(body).await;
    let _ = s.flush().await;
}

async fn pg_read_startup(s: &mut TcpStream) -> std::io::Result<()> {
    let mut hdr = [0u8; 8];
    s.read_exact(&mut hdr).await?;
    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
    if len > 8 {
        let mut rest = vec![0u8; len - 8];
        s.read_exact(&mut rest).await?;
    }
    Ok(())
}

async fn pg_read_msg(s: &mut TcpStream) -> std::io::Result<u8> {
    let mut hdr = [0u8; 5];
    s.read_exact(&mut hdr).await?;
    let len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
    if len > 4 {
        let mut body = vec![0u8; len - 4];
        s.read_exact(&mut body).await?;
    }
    Ok(hdr[0])
}

async fn pg_send_row(s: &mut TcpStream, val: &str) {
    let mut row = Vec::with_capacity(6 + val.len());
    row.extend_from_slice(&1i16.to_be_bytes());
    row.extend_from_slice(&i32::try_from(val.len()).unwrap().to_be_bytes());
    row.extend_from_slice(val.as_bytes());
    pg_write(s, b'D', &row).await;
}

async fn start_pg(fail_query_num: Option<usize>, ok_name: &'static str) -> MiniServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (connects, open_sockets, max_open_sockets) =
        (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let query_seq = Arc::new(AtomicUsize::new(0));
    let (c_cnt, open_c, max_c, q_seq) = (connects.clone(), open_sockets.clone(), max_open_sockets.clone(), query_seq);
    let task = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            c_cnt.fetch_add(1, Ordering::SeqCst);
            let cur = open_c.fetch_add(1, Ordering::SeqCst) + 1;
            max_c.fetch_max(cur, Ordering::SeqCst);
            let (open_g, q_seq) = (open_c.clone(), q_seq.clone());
            tokio::spawn(async move {
                let _guard = SocketGuard(open_g);
                if pg_read_startup(&mut s).await.is_err() {
                    return;
                }
                pg_write(&mut s, b'R', &0i32.to_be_bytes()).await;
                pg_write(&mut s, b'Z', b"I").await;
                while let Ok(tag) = pg_read_msg(&mut s).await {
                    if tag == b'X' {
                        return;
                    }
                    let qn = q_seq.fetch_add(1, Ordering::SeqCst) + 1;
                    if fail_query_num == Some(qn) {
                        pg_write(&mut s, b'E', b"SFATAL\0C57P01\0Mterminating connection\0\0").await;
                        return;
                    }
                    pg_send_row(&mut s, ok_name).await;
                    pg_write(&mut s, b'C', b"SELECT\0").await;
                    pg_write(&mut s, b'Z', b"I").await;
                }
            });
        }
    });
    MiniServer { addr, connects, open_sockets, max_open_sockets, task }
}

async fn my_write_pkt(s: &mut TcpStream, seq: u8, body: &[u8]) {
    let len = body.len();
    let mut buf = Vec::with_capacity(4 + len);
    buf.extend_from_slice(&[(len & 0xFF) as u8, ((len >> 8) & 0xFF) as u8, ((len >> 16) & 0xFF) as u8, seq]);
    buf.extend_from_slice(body);
    let _ = s.write_all(&buf).await;
    let _ = s.flush().await;
}

async fn my_read_pkt(s: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 4];
    s.read_exact(&mut hdr).await.ok()?;
    let len = (hdr[0] as usize) | ((hdr[1] as usize) << 8) | ((hdr[2] as usize) << 16);
    let mut body = vec![0u8; len];
    if len > 0 {
        s.read_exact(&mut body).await.ok()?;
    }
    Some((hdr[3], body))
}

async fn start_mysql(fail_query_num: Option<usize>, ok_name: &'static str) -> MiniServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (connects, open_sockets, max_open_sockets) =
        (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let query_seq = Arc::new(AtomicUsize::new(0));
    let (c_cnt, open_c, max_c, q_seq) = (connects.clone(), open_sockets.clone(), max_open_sockets.clone(), query_seq);
    let task = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            c_cnt.fetch_add(1, Ordering::SeqCst);
            let cur = open_c.fetch_add(1, Ordering::SeqCst) + 1;
            max_c.fetch_max(cur, Ordering::SeqCst);
            let (open_g, q_seq) = (open_c.clone(), q_seq.clone());
            tokio::spawn(async move {
                let _guard = SocketGuard(open_g);
                let caps: u32 = 0x01 | 0x0200 | 0x2000 | 0x8000 | 0x0008_0000 | 0x0020_0000 | 0x0100_0000;
                let mut g = vec![10];
                g.extend_from_slice(b"8.4.0-mini\0\x01\0\0\x0012345678\0");
                g.extend_from_slice(&(caps as u16).to_le_bytes());
                g.extend_from_slice(&[45, 2, 0]);
                g.extend_from_slice(&((caps >> 16) as u16).to_le_bytes());
                g.extend_from_slice(&[21, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
                g.extend_from_slice(b"901234567890\0mysql_native_password\0");
                my_write_pkt(&mut s, 0, &g).await;
                let Some((seq, _)) = my_read_pkt(&mut s).await else { return };
                my_write_pkt(&mut s, seq.wrapping_add(1), &[0x00, 0, 0, 2, 0, 0, 0]).await;
                while let Some((_, cmd)) = my_read_pkt(&mut s).await {
                    if cmd.first() == Some(&0x01) {
                        return;
                    }
                    let qn = q_seq.fetch_add(1, Ordering::SeqCst) + 1;
                    if fail_query_num == Some(qn) {
                        let mut err = vec![0xFF];
                        err.extend_from_slice(&4031u16.to_le_bytes());
                        err.extend_from_slice(b"#HY000disconnected");
                        my_write_pkt(&mut s, 1, &err).await;
                        return;
                    }
                    my_write_pkt(&mut s, 1, &[1]).await;
                    let col = [3, b'd', b'e', b'f', 0, 0, 0, 1, b'v', 0, 0x0c, 45, 0, 128, 0, 0, 0, 0xFD, 0, 0, 0, 0, 0];
                    my_write_pkt(&mut s, 2, &col).await;
                    let mut row = vec![ok_name.len() as u8];
                    row.extend_from_slice(ok_name.as_bytes());
                    my_write_pkt(&mut s, 3, &row).await;
                    my_write_pkt(&mut s, 4, &[0xFE, 0, 0, 2, 0]).await;
                }
            });
        }
    });
    MiniServer { addr, connects, open_sockets, max_open_sockets, task }
}

fn conn_draft(name: &str, engine: Engine, port: u16) -> Draft {
    let mut d = draft(name);
    d.engine = Some(engine);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d.auth = Some(Auth::None);
    d.save_mode = Some(SaveMode::Never);
    d
}

#[tokio::test]
async fn item1_pg_fatal_57p01_and_mysql_err_4031_on_reused_conn_retry_once() {
    let f = Fixture::new().await;
    let pg = start_pg(Some(2), "pg_ok").await;
    let c_pg = f.save(conn_draft("pg-57p01", Engine::Postgres, pg.addr.port()), "").await.unwrap();
    assert_eq!(f.db.list_databases(&c_pg.id, "").await.unwrap(), vec!["pg_ok"]);
    assert_eq!(f.db.list_databases(&c_pg.id, "").await.unwrap(), vec!["pg_ok"]);
    assert_eq!(pg.connects.load(Ordering::SeqCst), 2);

    let my = start_mysql(Some(2), "my_ok").await;
    let c_my = f.save(conn_draft("my-4031", Engine::MySql, my.addr.port()), "").await.unwrap();
    assert_eq!(f.db.list_databases(&c_my.id, "").await.unwrap(), vec!["my_ok"]);
    assert_eq!(f.db.list_databases(&c_my.id, "").await.unwrap(), vec!["my_ok"]);
    assert_eq!(my.connects.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn item2_save_during_slow_listing_returns_unavailable_not_locked() {
    let pg = FakePg::start(FakePgConfig { query_delay: Some(Duration::from_secs(30)), ..Default::default() }).await;
    let f = Fixture::new().await;
    let c = f.save(conn_draft("slow-save", Engine::Postgres, pg.addr.port()), "").await.unwrap();
    let db = Arc::clone(&f.db);
    let cid = c.id.clone();
    let running = tokio::spawn(async move { db.list_databases(&cid, "").await });
    tokio::time::sleep(Duration::from_millis(80)).await;
    let mut updated = draft_of(&c);
    updated.settings.comment = "updated".to_owned();
    f.db.save(SaveInput { draft: updated, ..Default::default() }).await.unwrap();
    let err = tokio::time::timeout(Duration::from_secs(2), running).await.unwrap().unwrap().unwrap_err();
    assert_eq!(err.code(), Code::Unavailable);
    assert_eq!(err.message(), "the database connection was closed");
}

#[tokio::test]
async fn item3_pool_close_zeroizes_password_with_lease_held() {
    let pg = FakePg::start(FakePgConfig {
        auth: super::fake_pg::AuthBehavior::Md5 { user: "app".to_owned(), password: CANARY.to_owned() },
        ..Default::default()
    })
    .await;
    let f = Fixture::new().await;
    let mut d = conn_draft("zeroize-close", Engine::Postgres, pg.addr.port());
    d.auth = Some(Auth::UserPassword);
    d.save_mode = Some(SaveMode::Forever);
    let c = f.save(d, CANARY).await.unwrap();

    let lease = f.db.acquire(&c.id, "").await.unwrap();
    assert!(lease.has_password());
    f.vault.lock();
    // FIFO barrier on the pool actor channel ensures ActorMsg::Lock -> PoolHandle::close ran
    // while `lease` is still held.
    f.db.pools.close_conn(&c.id).await;
    assert!(!lease.has_password(), "PoolHandle::close must clear password immediately even with lease held");
    assert_eq!(code(lease.handle().checkout(false).await), Code::FailedPrecondition);
    drop(lease);
}

#[tokio::test]
async fn item4_fresh_pool_failure_is_not_retried_pg_and_mysql() {
    let f = Fixture::new().await;
    let pg = start_pg(Some(1), "pg_ok").await;
    let c_pg = f.save(conn_draft("pg-fresh", Engine::Postgres, pg.addr.port()), "").await.unwrap();
    assert_eq!(code(f.db.list_databases(&c_pg.id, "").await), Code::DatabaseUnreachable);
    assert_eq!(pg.connects.load(Ordering::SeqCst), 1, "initial open_pool connection is not reused");

    let my = start_mysql(Some(1), "my_ok").await;
    let c_my = f.save(conn_draft("my-fresh", Engine::MySql, my.addr.port()), "").await.unwrap();
    assert_eq!(code(f.db.list_databases(&c_my.id, "").await), Code::DatabaseUnreachable);
    assert_eq!(my.connects.load(Ordering::SeqCst), 1, "initial open_pool connection is not reused");
}

#[tokio::test]
async fn item5_force_fresh_drops_idle_connections_before_dialing() {
    let pg = start_pg(None, "ok").await;
    let f = Fixture::new().await;
    let c = f.save(conn_draft("fresh-cap", Engine::Postgres, pg.addr.port()), "").await.unwrap();
    let lease = f.db.acquire(&c.id, "").await.unwrap();
    let handle = lease.handle();
    let mut held = Vec::new();
    for _ in 0..4 {
        held.push(handle.checkout(false).await.unwrap());
    }
    for conn in held {
        conn.return_to_pool();
    }
    assert_eq!(pg.open_sockets.load(Ordering::SeqCst), 4);
    let fresh = handle.checkout(true).await.unwrap();
    assert!(pg.max_open_sockets.load(Ordering::SeqCst) <= 4, "force_fresh must not exceed 4 live sockets");
    drop(fresh);
    drop(lease);
}

struct HangingSsh;
impl SshConfigs for HangingSsh {
    fn scope(&self, _conn: &fugue_storage::rusqlite::Connection, _config_id: &str, _workspace_id: &str) -> Result<Scope, Error> {
        Ok(global())
    }
    fn forward<'a>(&'a self, _c: &'a str, _w: &'a str, _h: &'a str, _p: u16) -> Answer<'a, Result<TunnelForward, Error>> {
        Box::pin(async {
            tokio::time::sleep(Duration::from_secs(60)).await;
            Err(Error::new(Code::SSHConnectFailed, "timed out"))
        })
    }
}

#[tokio::test]
async fn item7_test_connection_tunnel_timeout_has_no_tunnel_error_code() {
    let f = Fixture::locked(Some(Arc::new(HangingSsh)));
    f.unlock().await;
    let mut d = conn_draft("tun-timeout", Engine::Postgres, 5432);
    d.settings.ssh_config_id = "ssh-global".to_owned();
    tokio::time::pause();
    let db = Arc::clone(&f.db);
    let task =
        tokio::spawn(
            async move { db.test_connection(TestInput { draft: d, ..Default::default() }, CancellationToken::new(), |_| {}).await },
        );
    tokio::task::yield_now().await;
    tokio::time::advance(CONNECT_TIMEOUT + Duration::from_secs(1)).await;
    let res = task.await.unwrap().unwrap();
    tokio::time::resume();
    let failed = res.failed.unwrap();
    assert_eq!(failed.step, TestStep::Tunnel);
    assert_eq!(failed.error_code, Some(Code::DatabaseTunnelFailed));
    assert_eq!(failed.tunnel_error_code, None);
}

#[tokio::test]
async fn item8_dropping_used_database_without_close_frees_it_and_closes_sockets() {
    let pg = start_pg(None, "drop_ok").await;
    let dir = std::env::temp_dir().join(format!("fugue-db-drop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700).create(&dir).unwrap();
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_millis(1_793_613_600_500)));
    let store = Arc::new(Store::open(&dir, clock.as_ref(), &Sequence::new("host")).unwrap());
    let vault = Vault::new(MemoryKeyring, &Sequence::new("vault"), Arc::new(OsRandom), clock.clone()).unwrap();
    vault.unlock(secret("master-pw")).await.unwrap();
    let secrets = SecretStore::new(Arc::clone(&store), vault.clone(), clock.clone(), Arc::new(Sequence::new("secret")));
    let db = Database::new(Parts {
        store,
        vault,
        secrets,
        clock: clock.clone(),
        ids: Arc::new(Sequence::new("id")),
        random: Arc::new(OsRandom),
        ssh: None,
        host: Arc::new(Recorder::default()),
        home: PathBuf::new(),
    });
    let weak = Arc::downgrade(&db);
    let c = db.save(SaveInput { draft: conn_draft("no-close", Engine::Postgres, pg.addr.port()), ..Default::default() }).await.unwrap();
    assert_eq!(db.list_databases(&c.id, "").await.unwrap(), vec!["drop_ok"]);
    assert_eq!(pg.open_sockets.load(Ordering::SeqCst), 1);
    drop(db);
    assert!(weak.upgrade().is_none(), "Database must be freed without close()");
    for _ in 0..40 {
        if pg.open_sockets.load(Ordering::SeqCst) == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(pg.open_sockets.load(Ordering::SeqCst), 0, "dropping Database must close pool sockets");
    let _ = std::fs::remove_dir_all(&dir);
}

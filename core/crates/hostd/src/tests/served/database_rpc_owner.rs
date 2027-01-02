//! Served RPC tests for FUG-313 that really drop the Unix socket connection.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_database::SESSION_ORPHAN_GRACE;
use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_rpc::CallError;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::{started, Client, DEADLINE};

const CANCEL_CODE: u32 = 80877102;
const WAIT: Duration = Duration::from_secs(5);
const HALF_GRACE: Duration = Duration::from_secs(15);

#[derive(Default)]
struct Signals {
    saw_terminate: AtomicBool,
    saw_cancel: AtomicBool,
    live_conns: AtomicUsize,
    terminate_seen: Notify,
    query_started: Notify,
    cancel_seen: Notify,
    startup_seen: Notify,
    release_startup: Notify,
    pause_startup: AtomicBool,
}

struct OwnerPg {
    addr: SocketAddr,
    sig: Arc<Signals>,
    task: JoinHandle<()>,
}

impl Drop for OwnerPg {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn write_frame(s: &mut tokio::net::TcpStream, tag: u8, body: &[u8]) {
    let len = u32::try_from(body.len() + 4).unwrap();
    let mut hdr = [tag, 0, 0, 0, 0];
    hdr[1..].copy_from_slice(&len.to_be_bytes());
    let _ = s.write_all(&hdr).await;
    let _ = s.write_all(body).await;
    let _ = s.flush().await;
}

async fn send_param(s: &mut tokio::net::TcpStream, k: &str, v: &str) {
    write_frame(s, b'S', &[k.as_bytes(), &[0], v.as_bytes(), &[0]].concat()).await;
}

async fn handle_conn(mut s: tokio::net::TcpStream, sig: Arc<Signals>) {
    let mut hdr = [0u8; 8];
    if s.read_exact(&mut hdr).await.is_err() {
        return;
    }
    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
    if u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) == CANCEL_CODE {
        let mut rest = [0u8; 8];
        let _ = s.read_exact(&mut rest).await;
        sig.saw_cancel.store(true, Ordering::Release);
        sig.cancel_seen.notify_waiters();
        return;
    }
    if len > 8 {
        let mut rest = vec![0u8; len - 8];
        let _ = s.read_exact(&mut rest).await;
    }
    sig.live_conns.fetch_add(1, Ordering::AcqRel);
    struct LiveGuard(Arc<Signals>);
    impl Drop for LiveGuard {
        fn drop(&mut self) {
            self.0.live_conns.fetch_sub(1, Ordering::AcqRel);
        }
    }
    let _guard = LiveGuard(Arc::clone(&sig));
    if sig.pause_startup.load(Ordering::Acquire) {
        let release = sig.release_startup.notified();
        tokio::pin!(release);
        release.as_mut().enable();
        sig.startup_seen.notify_waiters();
        release.await;
    }
    write_frame(&mut s, b'R', &0i32.to_be_bytes()).await;
    send_param(&mut s, "client_encoding", "UTF8").await;
    send_param(&mut s, "standard_conforming_strings", "on").await;
    let mut bkd = [0u8; 8];
    bkd[..4].copy_from_slice(&10i32.to_be_bytes());
    bkd[4..].copy_from_slice(&99i32.to_be_bytes());
    write_frame(&mut s, b'K', &bkd).await;
    write_frame(&mut s, b'Z', b"I").await;

    let mut tx_status = b'I';
    let mut sql = String::new();
    loop {
        let mut fh = [0u8; 5];
        if s.read_exact(&mut fh).await.is_err() {
            return;
        }
        let fl = u32::from_be_bytes([fh[1], fh[2], fh[3], fh[4]]) as usize;
        let mut body = vec![0u8; fl.saturating_sub(4)];
        if !body.is_empty() && s.read_exact(&mut body).await.is_err() {
            return;
        }
        match fh[0] {
            b'X' => {
                sig.saw_terminate.store(true, Ordering::Release);
                sig.terminate_seen.notify_waiters();
                return;
            }
            b'P' => {
                let n = body.iter().position(|&b| b == 0).unwrap_or(0);
                let rest = &body[n + 1..];
                let qn = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
                sql = String::from_utf8_lossy(&rest[..qn]).into_owned();
                write_frame(&mut s, b'1', &[]).await;
            }
            b'B' => write_frame(&mut s, b'2', &[]).await,
            b'D' => {
                let mut desc = vec![0, 1];
                desc.extend_from_slice(b"v\0");
                desc.extend_from_slice(&[0; 6]);
                desc.extend_from_slice(&23u32.to_be_bytes());
                desc.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0]);
                write_frame(&mut s, b'T', &desc).await;
            }
            b'H' => {}
            b'C' => write_frame(&mut s, b'3', &[]).await,
            b'E' if sql.contains("SLEEP") => {
                let wait = sig.cancel_seen.notified();
                tokio::pin!(wait);
                wait.as_mut().enable();
                sig.query_started.notify_waiters();
                wait.await;
                write_frame(&mut s, b'E', b"SERROR\0C57014\0Mquery canceled\0\0").await;
            }
            b'E' if sql.eq_ignore_ascii_case("BEGIN") => {
                tx_status = b'T';
                write_frame(&mut s, b'C', b"BEGIN\0").await;
            }
            b'E' if sql.eq_ignore_ascii_case("ROLLBACK") => {
                tx_status = b'I';
                write_frame(&mut s, b'C', b"ROLLBACK\0").await;
            }
            b'E' => {
                let mut row = vec![0, 1, 0, 0, 0, 2];
                row.extend_from_slice(b"42");
                write_frame(&mut s, b'D', &row).await;
                write_frame(&mut s, b'C', b"SELECT 1\0").await;
            }
            b'Q' => {
                let mut desc = vec![0, 1];
                desc.extend_from_slice(b"datname\0");
                desc.extend_from_slice(&[0; 6]);
                desc.extend_from_slice(&25u32.to_be_bytes());
                desc.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0]);
                write_frame(&mut s, b'T', &desc).await;
                let mut row = vec![0, 1, 0, 0, 0, 3];
                row.extend_from_slice(b"app");
                write_frame(&mut s, b'D', &row).await;
                write_frame(&mut s, b'C', b"SELECT 1\0").await;
                write_frame(&mut s, b'Z', &[tx_status]).await;
            }
            b'S' => write_frame(&mut s, b'Z', &[tx_status]).await,
            _ => {}
        }
    }
}

impl OwnerPg {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let sig = Arc::new(Signals::default());
        let s = Arc::clone(&sig);
        let task = tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let sig = Arc::clone(&s);
                tokio::spawn(handle_conn(tcp, sig));
            }
        });
        Self { addr, sig, task }
    }
}

fn db_conn(name: &str, port: u16) -> pb::DbConnection {
    pb::DbConnection {
        name: name.to_owned(),
        engine: pb::DbEngine::DB_ENGINE_POSTGRES.into(),
        host: "127.0.0.1".to_owned(),
        port: u32::from(port),
        user: "app".to_owned(),
        database: "app".to_owned(),
        env_label: "dev".to_owned(),
        auth: pb::DbAuth::DB_AUTH_NONE.into(),
        save_mode: pb::DbSaveMode::DB_SAVE_MODE_NEVER.into(),
        scope_kind: pb::DbScopeKind::DB_SCOPE_KIND_GLOBAL.into(),
        ssl: pb::DbSsl { mode: pb::DbSslMode::DB_SSL_MODE_DISABLE.into(), ..Default::default() }.into(),
        ..Default::default()
    }
}

macro_rules! db_call {
    ($client:expr, $method:literal, $req:expr) => {
        $client.0.unary(concat!("/fugue.database.v1.DatabaseService/", $method), $req, Some(DEADLINE))
    };
}

async fn save_conn(app: &Client, name: &str, port: u16) -> String {
    let req = pb::SaveConnectionRequest { connection: db_conn(name, port).into(), ..Default::default() };
    let saved: pb::SaveConnectionResponse = db_call!(app, "SaveConnection", req).await.unwrap();
    saved.connection.into_option().unwrap().id
}

async fn save_and_open(app: &Client, name: &str, port: u16) -> (String, String) {
    let conn_id = save_conn(app, name, port).await;
    let req = pb::OpenSessionRequest { connection_id: conn_id.clone(), ..Default::default() };
    let opened: pb::OpenSessionResponse = db_call!(app, "OpenSession", req).await.unwrap();
    (conn_id, opened.session_id)
}

async fn run_sql(client: &Client, sid: &str, sql: &str) -> Result<pb::RunQueryResponse, CallError> {
    db_call!(client, "RunQuery", pb::RunQueryRequest { session_id: sid.to_owned(), sql: sql.to_owned(), ..Default::default() }).await
}

async fn tx_state(client: &Client, sid: &str) -> Result<pb::TransactionStateResponse, CallError> {
    db_call!(client, "TransactionState", pb::TransactionStateRequest { session_id: sid.to_owned(), ..Default::default() }).await
}

#[tokio::test(flavor = "multi_thread")]
async fn drop_socket_then_grace_ends_terminates_session_and_drops_grants() {
    let (host, owner) = started().await;
    let pg = OwnerPg::start().await;
    let (_cid, sid) = save_and_open(&owner, "drop-expire", pg.addr.port()).await;
    run_sql(&owner, &sid, "BEGIN").await.unwrap();
    assert!(tx_state(&owner, &sid).await.unwrap().state.into_option().unwrap().open);

    let grant_req = pb::RegisterExportGrantRequest {
        session_id: sid.clone(),
        path: host.path("out.csv").to_string_lossy().into_owned(),
        overwrite_allowed: true,
        ..Default::default()
    };
    let _grant: pb::RegisterExportGrantResponse = db_call!(&owner, "RegisterExportGrant", grant_req).await.unwrap();

    let term = pg.sig.terminate_seen.notified();
    tokio::pin!(term);
    term.as_mut().enable();
    drop(owner);
    host.wait_closed_hooks(1, WAIT).await;

    host.clock.advance(SESSION_ORPHAN_GRACE + Duration::from_secs(1));
    tokio::time::timeout(WAIT, term).await.unwrap();
    assert!(pg.sig.saw_terminate.load(Ordering::Acquire));

    let next = host.app().await;
    assert_eq!(tx_state(&next, &sid).await.unwrap_err().code, "not_found");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reconnect_inside_grace_keeps_transaction_and_survives_grace() {
    let (host, owner) = started().await;
    let pg = OwnerPg::start().await;
    let (_cid, sid) = save_and_open(&owner, "drop-reclaim", pg.addr.port()).await;
    run_sql(&owner, &sid, "BEGIN").await.unwrap();

    drop(owner);
    host.wait_closed_hooks(1, WAIT).await;
    host.clock.advance(HALF_GRACE);

    let reclaimed = host.app().await;
    assert!(tx_state(&reclaimed, &sid).await.unwrap().state.into_option().unwrap().open);
    host.clock.advance(SESSION_ORPHAN_GRACE * 2);
    assert!(run_sql(&reclaimed, &sid, "SELECT 1").await.unwrap().results[0].error.as_option().is_none());
    assert!(!pg.sig.saw_terminate.load(Ordering::Acquire));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn running_statement_at_socket_drop_is_canceled_and_reclaimable() {
    let (host, owner) = started().await;
    let pg = OwnerPg::start().await;
    let (_cid, sid) = save_and_open(&owner, "drop-cancel", pg.addr.port()).await;
    run_sql(&owner, &sid, "BEGIN").await.unwrap();

    let (qs, cs) = (pg.sig.query_started.notified(), pg.sig.cancel_seen.notified());
    tokio::pin!(qs);
    tokio::pin!(cs);
    qs.as_mut().enable();
    cs.as_mut().enable();

    let task = tokio::spawn({
        let sid = sid.clone();
        async move {
            let _ = run_sql(&owner, &sid, "SELECT SLEEP").await;
            drop(owner);
        }
    });
    tokio::time::timeout(WAIT, qs).await.unwrap();
    task.abort();
    let _ = task.await;
    host.wait_closed_hooks(1, WAIT).await;

    tokio::time::timeout(WAIT, cs).await.unwrap();
    assert!(pg.sig.saw_cancel.load(Ordering::Acquire));

    let next = host.app().await;
    assert!(tx_state(&next, &sid).await.unwrap().state.into_option().unwrap().open);
    let ran = tokio::time::timeout(WAIT, async {
        loop {
            match run_sql(&next, &sid, "SELECT 1").await {
                Ok(res) => return res,
                Err(err) if err.code == "failed_precondition" => tokio::time::sleep(Duration::from_millis(10)).await,
                Err(err) => panic!("unexpected error after cancel: {err:?}"),
            }
        }
    })
    .await
    .unwrap();
    assert!(ran.results[0].error.as_option().is_none());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn second_connection_cannot_steal_from_live_owner() {
    let (host, owner) = started().await;
    let pg = OwnerPg::start().await;
    let (_cid, sid) = save_and_open(&owner, "drop-live-owner", pg.addr.port()).await;

    let other = host.app().await;
    assert!(!tx_state(&other, &sid).await.unwrap().state.into_option().unwrap().open);
    drop(other);
    host.wait_closed_hooks(1, WAIT).await;

    host.clock.advance(SESSION_ORPHAN_GRACE * 2);
    assert!(run_sql(&owner, &sid, "SELECT 1").await.unwrap().results[0].error.as_option().is_none());
    assert!(!pg.sig.saw_terminate.load(Ordering::Acquire));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn drop_socket_during_open_session_leaves_no_session() {
    let (host, owner) = started().await;
    let pg = OwnerPg::start().await;
    let conn_id = save_conn(&owner, "drop-open", pg.addr.port()).await;
    // Warm the pool first so we only pause and measure the session's dedicated connection.
    let list_req = pb::ListDatabasesRequest { id: conn_id.clone(), ..Default::default() };
    let listed: pb::ListDatabasesResponse = db_call!(&owner, "ListDatabases", list_req).await.unwrap();
    assert!(!listed.databases.is_empty(), "pool warm-up must succeed");
    let baseline = pg.sig.live_conns.load(Ordering::Acquire);
    pg.sig.pause_startup.store(true, Ordering::Release);

    let seen = pg.sig.startup_seen.notified();
    tokio::pin!(seen);
    seen.as_mut().enable();
    let opening = tokio::spawn(async move {
        let req = pb::OpenSessionRequest { connection_id: conn_id, ..Default::default() };
        let _: Result<pb::OpenSessionResponse, _> = db_call!(&owner, "OpenSession", req).await;
    });
    tokio::time::timeout(WAIT, seen).await.unwrap();
    opening.abort();
    let _ = opening.await;
    host.wait_closed_hooks(1, WAIT).await;

    pg.sig.release_startup.notify_waiters();
    host.clock.advance(SESSION_ORPHAN_GRACE + Duration::from_secs(1));
    tokio::time::timeout(WAIT, async {
        while pg.sig.live_conns.load(Ordering::Acquire) > baseline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    host.stop().await;
}

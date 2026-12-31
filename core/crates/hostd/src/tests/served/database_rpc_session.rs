//! Served RPC tests for `OpenSession`, `CloseSession`, `RunQuery`, and `CancelQuery`.

use std::net::SocketAddr;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine as _;
use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_rpc::{decode_message, CallError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::super::{callers, whole};
use super::{started, DEADLINE};

const CANCEL_CODE: u32 = 80877102;

struct ExtPg {
    addr: SocketAddr,
    query_started: Arc<Notify>,
    task: JoinHandle<()>,
}

impl Drop for ExtPg {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn write_frame(s: &mut tokio::net::TcpStream, tag: u8, body: &[u8]) {
    let len = u32::try_from(body.len() + 4).unwrap();
    let mut hdr = [0u8; 5];
    hdr[0] = tag;
    hdr[1..].copy_from_slice(&len.to_be_bytes());
    let _ = s.write_all(&hdr).await;
    let _ = s.write_all(body).await;
    let _ = s.flush().await;
}

async fn send_param(s: &mut tokio::net::TcpStream, k: &str, v: &str) {
    let mut b = Vec::new();
    b.extend_from_slice(k.as_bytes());
    b.push(0);
    b.extend_from_slice(v.as_bytes());
    b.push(0);
    write_frame(s, b'S', &b).await;
}

impl ExtPg {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let cancel_notify = Arc::new(Notify::new());
        let query_started = Arc::new(Notify::new());
        let cn = Arc::clone(&cancel_notify);
        let qs = Arc::clone(&query_started);
        let task = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let cn = Arc::clone(&cn);
                let qs = Arc::clone(&qs);
                tokio::spawn(async move {
                    let mut hdr = [0u8; 8];
                    if s.read_exact(&mut hdr).await.is_err() {
                        return;
                    }
                    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
                    let code = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
                    if code == CANCEL_CODE {
                        let mut rest = [0u8; 8];
                        let _ = s.read_exact(&mut rest).await;
                        cn.notify_waiters();
                        return;
                    }
                    if len > 8 {
                        let mut rest = vec![0u8; len - 8];
                        let _ = s.read_exact(&mut rest).await;
                    }
                    write_frame(&mut s, b'R', &0i32.to_be_bytes()).await;
                    send_param(&mut s, "client_encoding", "UTF8").await;
                    send_param(&mut s, "standard_conforming_strings", "on").await;
                    let mut bkd = [0u8; 8];
                    bkd[..4].copy_from_slice(&10i32.to_be_bytes());
                    bkd[4..].copy_from_slice(&99i32.to_be_bytes());
                    write_frame(&mut s, b'K', &bkd).await;
                    write_frame(&mut s, b'Z', b"I").await;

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
                            b'X' => return,
                            b'P' => {
                                let n = body.iter().position(|&b| b == 0).unwrap_or(0);
                                let rest = &body[n + 1..];
                                let qn = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
                                sql = String::from_utf8_lossy(&rest[..qn]).into_owned();
                                write_frame(&mut s, b'1', &[]).await;
                            }
                            b'B' => write_frame(&mut s, b'2', &[]).await,
                            b'D' => {
                                if sql.contains("SLEEP") {
                                    write_frame(&mut s, b'n', &[]).await;
                                } else {
                                    let mut desc = vec![0, 1];
                                    desc.extend_from_slice(b"v\0");
                                    desc.extend_from_slice(&[0; 6]);
                                    desc.extend_from_slice(&23u32.to_be_bytes());
                                    desc.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0]);
                                    write_frame(&mut s, b'T', &desc).await;
                                }
                            }
                            b'H' => {}
                            b'C' => write_frame(&mut s, b'3', &[]).await,
                            b'E' if sql.contains("SLEEP") => {
                                let wait = cn.notified();
                                tokio::pin!(wait);
                                wait.as_mut().enable();
                                qs.notify_waiters();
                                wait.await;
                                write_frame(&mut s, b'E', b"SERROR\0C57014\0Mquery canceled\0\0").await;
                            }
                            b'E' => {
                                let mut row = vec![0, 1, 0, 0, 0, 2];
                                row.extend_from_slice(b"42");
                                write_frame(&mut s, b'D', &row).await;
                                write_frame(&mut s, b'C', b"SELECT 1\0").await;
                            }
                            b'S' => write_frame(&mut s, b'Z', b"I").await,
                            _ => {}
                        }
                    }
                });
            }
        });
        Self { addr, query_started, task }
    }
}

fn db_conn(name: &str, port: u16, label: &str, engine: pb::DbEngine) -> pb::DbConnection {
    pb::DbConnection {
        name: name.to_owned(),
        engine: engine.into(),
        host: "127.0.0.1".to_owned(),
        port: u32::from(port),
        user: "app".to_owned(),
        database: "app".to_owned(),
        env_label: label.to_owned(),
        auth: pb::DbAuth::DB_AUTH_NONE.into(),
        save_mode: pb::DbSaveMode::DB_SAVE_MODE_NEVER.into(),
        scope_kind: pb::DbScopeKind::DB_SCOPE_KIND_GLOBAL.into(),
        ssl: pb::DbSsl { mode: pb::DbSslMode::DB_SSL_MODE_DISABLE.into(), ..Default::default() }.into(),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn session_open_run_warning_detail_cancel_close_and_app_only() {
    let (host, app) = started().await;
    let pg = ExtPg::start().await;

    // Non-app client is refused.
    let cli = host.client(hostpb::ClientKind::CLIENT_KIND_CLI).await;
    let refused: CallError = cli
        .0
        .unary::<_, pb::OpenSessionResponse>(
            "/fugue.database.v1.DatabaseService/OpenSession",
            pb::OpenSessionRequest::default(),
            Some(DEADLINE),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, "permission_denied");

    // Save prod PG connection and open session.
    let saved: pb::SaveConnectionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/SaveConnection",
            pb::SaveConnectionRequest {
                connection: db_conn("sess-prod", pg.addr.port(), "prod", pb::DbEngine::DB_ENGINE_POSTGRES).into(),
                ..Default::default()
            },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let conn_id = saved.connection.into_option().unwrap().id;

    // Other database returns unimplemented.
    let other_err: CallError = app
        .0
        .unary::<_, pb::OpenSessionResponse>(
            "/fugue.database.v1.DatabaseService/OpenSession",
            pb::OpenSessionRequest { connection_id: conn_id.clone(), database: "elsewhere".to_owned(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap_err();
    assert_eq!(other_err.code, "unimplemented");

    // OpenSession -> RunQuery (warning_required with warning_reasons).
    let opened: pb::OpenSessionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/OpenSession",
            pb::OpenSessionRequest { connection_id: conn_id, ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let sid = opened.session_id;

    let warn_err: CallError = app
        .0
        .unary::<_, pb::RunQueryResponse>(
            "/fugue.database.v1.DatabaseService/RunQuery",
            pb::RunQueryRequest { session_id: sid.clone(), sql: "DELETE FROM items".to_owned(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap_err();
    assert_eq!(warn_err.code, "failed_precondition");
    // Also read ErrorDetail over raw HTTP to verify warning_reasons on the wire.
    let mut raw = callers::hello(&host, Some("CLIENT_KIND_APP")).await;
    let body = format!(r#"{{"sessionId":"{sid}","sql":"DELETE FROM items"}}"#);
    callers::send(&mut raw, "fugue.database.v1.DatabaseService/RunQuery", "application/json", "", body.as_bytes()).await;
    let resp = whole::answer(&mut raw).await;
    let json_body = resp.split_once("\r\n\r\n").unwrap().1;
    let parsed: serde_json::Value = serde_json::from_str(json_body).unwrap();
    let value_b64 = parsed["details"][0]["value"].as_str().unwrap();
    let detail_bytes = STANDARD_NO_PAD.decode(value_b64).unwrap();
    let detail: hostpb::ErrorDetail = decode_message(&detail_bytes).unwrap();
    assert_eq!(detail.code, "database.warning_required");
    assert_eq!(detail.warning_reasons, vec!["write", "no_where"]);

    // RunQuery succeeds when read-only.
    let ran: pb::RunQueryResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/RunQuery",
            pb::RunQueryRequest { session_id: sid.clone(), sql: "SELECT 42".to_owned(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert_eq!(ran.results[0].rows[0].cells[0].int_value, 42);

    // Idle CancelQuery returns canceled=false.
    let idle_cancel: pb::CancelQueryResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/CancelQuery",
            pb::CancelQueryRequest { session_id: sid.clone(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert!(!idle_cancel.canceled);

    // CancelQuery stops a running query.
    let started = pg.query_started.notified();
    tokio::pin!(started);
    started.as_mut().enable();
    let app_run = host.app().await;
    let sid_run = sid.clone();
    let running = tokio::spawn(async move {
        app_run
            .0
            .unary::<_, pb::RunQueryResponse>(
                "/fugue.database.v1.DatabaseService/RunQuery",
                pb::RunQueryRequest { session_id: sid_run, sql: "SELECT SLEEP".to_owned(), ..Default::default() },
                Some(DEADLINE),
            )
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), started).await.unwrap();
    let canceled: pb::CancelQueryResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/CancelQuery",
            pb::CancelQueryRequest { session_id: sid.clone(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert!(canceled.canceled);
    let stopped = running.await.unwrap().unwrap();
    assert_eq!(stopped.results[0].error.as_option().unwrap().error_code, "canceled");

    // CloseSession twice succeeds.
    let _: pb::CloseSessionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/CloseSession",
            pb::CloseSessionRequest { session_id: sid.clone(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let _: pb::CloseSessionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/CloseSession",
            pb::CloseSessionRequest { session_id: sid, ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();

    // MySQL connection returns unimplemented.
    let saved_my: pb::SaveConnectionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/SaveConnection",
            pb::SaveConnectionRequest {
                connection: db_conn("sess-my", 3306, "dev", pb::DbEngine::DB_ENGINE_MYSQL).into(),
                ..Default::default()
            },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let my_id = saved_my.connection.into_option().unwrap().id;
    let my_err: CallError = app
        .0
        .unary::<_, pb::OpenSessionResponse>(
            "/fugue.database.v1.DatabaseService/OpenSession",
            pb::OpenSessionRequest { connection_id: my_id, ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap_err();
    assert_eq!(my_err.code, "unimplemented");

    host.stop().await;
}

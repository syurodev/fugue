//! Served RPC tests for `FetchPage`, `FetchCell`, `TransactionState`, `Commit`, and `Rollback`.

use std::net::SocketAddr;
use std::sync::Arc;

use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_rpc::CallError;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::{started, DEADLINE};

const CANARY: &str = "canary-pg-tx-9c12";

struct PagingPg {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Drop for PagingPg {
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

async fn send_row_text(s: &mut tokio::net::TcpStream, data: &[u8]) {
    let mut body = Vec::with_capacity(6 + data.len());
    body.extend_from_slice(&1i16.to_be_bytes());
    body.extend_from_slice(&i32::try_from(data.len()).unwrap().to_be_bytes());
    body.extend_from_slice(data);
    write_frame(s, b'D', &body).await;
}

impl PagingPg {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut hdr = [0u8; 8];
                    if s.read_exact(&mut hdr).await.is_err() {
                        return;
                    }
                    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
                    if len > 8 {
                        let mut rest = vec![0u8; len - 8];
                        let _ = s.read_exact(&mut rest).await;
                    }
                    write_frame(&mut s, b'R', &0i32.to_be_bytes()).await;
                    send_param(&mut s, "client_encoding", "UTF8").await;
                    send_param(&mut s, "standard_conforming_strings", "on").await;
                    write_frame(&mut s, b'K', &[0, 0, 0, 10, 0, 0, 0, 99]).await;
                    write_frame(&mut s, b'Z', b"I").await;

                    let mut sql = String::new();
                    let mut tx_status = b'I';
                    let mut row_idx = 0usize;
                    let big_text = Arc::new(vec![b't'; 64 * 1024 + 128]);
                    let mut described_portal = false;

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
                                row_idx = 0;
                                described_portal = false;
                                write_frame(&mut s, b'1', &[]).await;
                            }
                            b'B' => write_frame(&mut s, b'2', &[]).await,
                            b'D' => {
                                if sql.starts_with("SELECT") {
                                    let mut desc = vec![0, 1];
                                    desc.extend_from_slice(b"v\0");
                                    desc.extend_from_slice(&[0; 6]);
                                    desc.extend_from_slice(&25u32.to_be_bytes());
                                    desc.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0]);
                                    write_frame(&mut s, b'T', &desc).await;
                                    described_portal = true;
                                } else {
                                    write_frame(&mut s, b'n', &[]).await;
                                }
                            }
                            b'H' => {}
                            b'C' => {
                                described_portal = false;
                                write_frame(&mut s, b'3', &[]).await;
                            }
                            b'E' if described_portal => {
                                let n = body.iter().position(|&b| b == 0).unwrap_or(body.len());
                                let max_rows = body.get(n + 1..n + 5).map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0);
                                let limit = if max_rows <= 0 { 3 } else { usize::try_from(max_rows).unwrap_or(3) };
                                let mut sent = 0usize;
                                while row_idx < 3 && sent < limit {
                                    if row_idx == 0 {
                                        send_row_text(&mut s, &big_text).await;
                                    } else {
                                        send_row_text(&mut s, format!("row-{row_idx}").as_bytes()).await;
                                    }
                                    row_idx += 1;
                                    sent += 1;
                                }
                                if row_idx < 3 {
                                    write_frame(&mut s, b's', &[]).await;
                                } else {
                                    described_portal = false;
                                    write_frame(&mut s, b'C', b"SELECT 3\0").await;
                                }
                            }
                            b'E' if sql == "BEGIN" => {
                                tx_status = b'T';
                                write_frame(&mut s, b'C', b"BEGIN\0").await;
                            }
                            b'E' if sql == "COMMIT" => {
                                tx_status = b'I';
                                let err = format!("SERROR\0C23503\0Mfk {CANARY}\0\0");
                                write_frame(&mut s, b'E', err.as_bytes()).await;
                            }
                            b'E' if sql == "ROLLBACK" => {
                                tx_status = b'I';
                                write_frame(&mut s, b'C', b"ROLLBACK\0").await;
                            }
                            b'E' => write_frame(&mut s, b'C', b"OK\0").await,
                            b'S' => {
                                described_portal = false;
                                write_frame(&mut s, b'Z', &[tx_status]).await;
                            }
                            _ => {}
                        }
                    }
                });
            }
        });
        Self { addr, task }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn paging_fetch_cell_and_tx_rpcs_over_router() {
    let (host, app) = started().await;
    let pg = PagingPg::start().await;

    // Non-app client refused on all 5 new RPCs.
    let cli = host.client(hostpb::ClientKind::CLIENT_KIND_CLI).await;
    for (method, req_err) in [
        (
            "FetchPage",
            cli.0
                .unary::<_, pb::FetchPageResponse>(
                    "/fugue.database.v1.DatabaseService/FetchPage",
                    pb::FetchPageRequest::default(),
                    Some(DEADLINE),
                )
                .await
                .unwrap_err(),
        ),
        (
            "FetchCell",
            cli.0
                .unary::<_, pb::FetchCellResponse>(
                    "/fugue.database.v1.DatabaseService/FetchCell",
                    pb::FetchCellRequest::default(),
                    Some(DEADLINE),
                )
                .await
                .unwrap_err(),
        ),
        (
            "TransactionState",
            cli.0
                .unary::<_, pb::TransactionStateResponse>(
                    "/fugue.database.v1.DatabaseService/TransactionState",
                    pb::TransactionStateRequest::default(),
                    Some(DEADLINE),
                )
                .await
                .unwrap_err(),
        ),
        (
            "Commit",
            cli.0
                .unary::<_, pb::CommitResponse>("/fugue.database.v1.DatabaseService/Commit", pb::CommitRequest::default(), Some(DEADLINE))
                .await
                .unwrap_err(),
        ),
        (
            "Rollback",
            cli.0
                .unary::<_, pb::RollbackResponse>(
                    "/fugue.database.v1.DatabaseService/Rollback",
                    pb::RollbackRequest::default(),
                    Some(DEADLINE),
                )
                .await
                .unwrap_err(),
        ),
    ] {
        assert_eq!(req_err.code, "permission_denied", "{method}");
    }

    let saved: pb::SaveConnectionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/SaveConnection",
            pb::SaveConnectionRequest {
                connection: pb::DbConnection {
                    name: "paging-dev".to_owned(),
                    engine: pb::DbEngine::DB_ENGINE_POSTGRES.into(),
                    host: "127.0.0.1".to_owned(),
                    port: u32::from(pg.addr.port()),
                    user: "app".to_owned(),
                    database: "app".to_owned(),
                    env_label: "dev".to_owned(),
                    auth: pb::DbAuth::DB_AUTH_NONE.into(),
                    save_mode: pb::DbSaveMode::DB_SAVE_MODE_NEVER.into(),
                    scope_kind: pb::DbScopeKind::DB_SCOPE_KIND_GLOBAL.into(),
                    ssl: pb::DbSsl { mode: pb::DbSslMode::DB_SSL_MODE_DISABLE.into(), ..Default::default() }.into(),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let conn_id = saved.connection.into_option().unwrap().id;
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

    // RunQuery returns page 1 (2 rows, has_more = true) with row 0 truncated.
    let ran: pb::RunQueryResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/RunQuery",
            pb::RunQueryRequest { session_id: sid.clone(), sql: "SELECT v".to_owned(), page_rows: 2, ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let r0 = &ran.results[0];
    assert!(r0.has_more && !r0.cut);
    assert_eq!(r0.rows.len(), 2);
    assert!(r0.rows[0].cells[0].truncated);

    // FetchCell retrieves full bytes of truncated cell (64 KiB + 128).
    let cell: pb::FetchCellResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/FetchCell",
            pb::FetchCellRequest {
                session_id: sid.clone(),
                query_id: ran.query_id.clone(),
                result_index: 0,
                row: 0,
                column: 0,
                ..Default::default()
            },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert_eq!(cell.data.len(), 64 * 1024 + 128);
    assert!(!cell.truncated);

    // FetchPage returns last row and closes cursor.
    let page2: pb::FetchPageResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/FetchPage",
            pb::FetchPageRequest { session_id: sid.clone(), query_id: ran.query_id.clone(), page_rows: 2, ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let p2r = page2.result.into_option().unwrap();
    assert!(!p2r.has_more);
    assert_eq!(p2r.rows.len(), 1);
    assert_eq!(p2r.rows[0].cells[0].text, "row-2");

    // Second FetchPage gives cursor_expired (not_found).
    let expired: CallError = app
        .0
        .unary::<_, pb::FetchPageResponse>(
            "/fugue.database.v1.DatabaseService/FetchPage",
            pb::FetchPageRequest { session_id: sid.clone(), query_id: ran.query_id, page_rows: 2, ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap_err();
    assert_eq!(expired.code, "not_found");

    // BEGIN -> TransactionState(open=true) -> failing Commit (no canary!) -> Rollback.
    let _: pb::RunQueryResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/RunQuery",
            pb::RunQueryRequest { session_id: sid.clone(), sql: "BEGIN".to_owned(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let st: pb::TransactionStateResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/TransactionState",
            pb::TransactionStateRequest { session_id: sid.clone(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert!(st.state.as_option().unwrap().open);

    let commit_err: CallError = app
        .0
        .unary::<_, pb::CommitResponse>(
            "/fugue.database.v1.DatabaseService/Commit",
            pb::CommitRequest { session_id: sid.clone(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap_err();
    assert_eq!(commit_err.code, "failed_precondition");
    assert!(!commit_err.host_message.unwrap_or_default().contains(CANARY));

    let rb: pb::RollbackResponse = app
        .0
        .unary("/fugue.database.v1.DatabaseService/Rollback", pb::RollbackRequest { session_id: sid, ..Default::default() }, Some(DEADLINE))
        .await
        .unwrap();
    assert!(!rb.state.as_option().unwrap().open);

    host.stop().await;
}

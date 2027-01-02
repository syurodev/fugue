//! Served RPC tests for `BrowseTable` and `CountRows`.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_rpc::CallError;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::{started, DEADLINE};

struct BrowsePg {
    addr: SocketAddr,
    queries: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl Drop for BrowsePg {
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

async fn write_param(s: &mut tokio::net::TcpStream, k: &str, v: &str) {
    let mut body = Vec::with_capacity(k.len() + v.len() + 2);
    body.extend_from_slice(k.as_bytes());
    body.push(0);
    body.extend_from_slice(v.as_bytes());
    body.push(0);
    write_frame(s, b'S', &body).await;
}

async fn write_row_desc(s: &mut tokio::net::TcpStream, cols: &[(&str, u32)]) {
    let mut body = Vec::new();
    body.extend_from_slice(&i16::try_from(cols.len()).unwrap().to_be_bytes());
    for (name, oid) in cols {
        body.extend_from_slice(name.as_bytes());
        body.push(0);
        body.extend_from_slice(&0u32.to_be_bytes());
        body.extend_from_slice(&0i16.to_be_bytes());
        body.extend_from_slice(&oid.to_be_bytes());
        body.extend_from_slice(&(-1i16).to_be_bytes());
        body.extend_from_slice(&(-1i32).to_be_bytes());
        body.extend_from_slice(&0i16.to_be_bytes());
    }
    write_frame(s, b'T', &body).await;
}

async fn write_row(s: &mut tokio::net::TcpStream, cols: &[&[u8]]) {
    let mut body = Vec::new();
    body.extend_from_slice(&i16::try_from(cols.len()).unwrap().to_be_bytes());
    for col in cols {
        body.extend_from_slice(&i32::try_from(col.len()).unwrap().to_be_bytes());
        body.extend_from_slice(col);
    }
    write_frame(s, b'D', &body).await;
}

async fn handle_conn(mut s: tokio::net::TcpStream, queries: Arc<Mutex<Vec<String>>>) {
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
    write_param(&mut s, "client_encoding", "UTF8").await;
    write_param(&mut s, "standard_conforming_strings", "on").await;
    write_frame(&mut s, b'K', &[0, 0, 0, 1, 0, 0, 0, 2]).await;
    write_frame(&mut s, b'Z', b"I").await;

    let mut tx = b'I';
    let mut cur_sql = String::new();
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
            b'Q' => {
                let sql = String::from_utf8_lossy(&body);
                if sql.starts_with("BEGIN") {
                    tx = b'T';
                } else if sql.starts_with("COMMIT") || sql.starts_with("ROLLBACK") {
                    tx = b'I';
                }
                write_frame(&mut s, b'C', b"OK\0").await;
                write_frame(&mut s, b'Z', &[tx]).await;
            }
            b'P' => {
                let end = body.iter().position(|&b| b == 0).unwrap_or(0);
                let rest = &body[end + 1..];
                let send = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
                cur_sql = String::from_utf8_lossy(&rest[..send]).into_owned();
                queries.lock().unwrap().push(cur_sql.clone());
                write_frame(&mut s, b'1', &[]).await;
            }
            b'B' => write_frame(&mut s, b'2', &[]).await,
            b'D' => {
                if cur_sql.starts_with("BEGIN READ ONLY") {
                    write_frame(&mut s, b'n', &[]).await;
                } else if cur_sql.starts_with("SELECT COUNT(*)") {
                    write_row_desc(&mut s, &[("count", 20)]).await;
                } else {
                    write_row_desc(&mut s, &[("id", 23), ("name", 25)]).await;
                }
            }
            b'E' => {
                if cur_sql.contains("c.reltuples") {
                    write_row(&mut s, &[b"10", b"r", b"2", b"", b"t"]).await;
                } else if cur_sql.contains("a.attidentity") {
                    write_row(&mut s, &[b"id", b"integer", b"f", b"", b"f", b"", b"1", b"", b""]).await;
                } else if cur_sql.starts_with("BEGIN READ ONLY") {
                    tx = b'T';
                    write_frame(&mut s, b'C', b"BEGIN\0").await;
                    continue;
                } else if cur_sql.starts_with("SELECT COUNT(*)") {
                    write_row(&mut s, &[b"7"]).await;
                } else if cur_sql.starts_with("SELECT *") {
                    write_row(&mut s, &[b"1", b"alice"]).await;
                }
                write_frame(&mut s, b'C', b"SELECT 1\0").await;
            }
            b'C' => write_frame(&mut s, b'3', &[]).await,
            b'S' => write_frame(&mut s, b'Z', &[tx]).await,
            _ => {}
        }
    }
}

impl BrowsePg {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let queries = Arc::new(Mutex::new(Vec::new()));
        let q = Arc::clone(&queries);
        let task = tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let q = Arc::clone(&q);
                tokio::spawn(handle_conn(s, q));
            }
        });
        Self { addr, queries, task }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn browse_table_and_count_rows_round_trip() {
    let pg = BrowsePg::start().await;
    let (host, app) = started().await;

    let save_req = pb::SaveConnectionRequest {
        connection: Some(pb::DbConnection {
            name: "pg-browse".to_owned(),
            engine: pb::DbEngine::DB_ENGINE_POSTGRES.into(),
            host: "127.0.0.1".to_owned(),
            port: u32::from(pg.addr.port()),
            database: "shop".to_owned(),
            user: "app".to_owned(),
            auth: pb::DbAuth::DB_AUTH_NONE.into(),
            save_mode: pb::DbSaveMode::DB_SAVE_MODE_NEVER.into(),
            ssl: Some(pb::DbSsl { mode: pb::DbSslMode::DB_SSL_MODE_DISABLE.into(), ..Default::default() }).into(),
            env_label: "dev".to_owned(),
            scope_kind: pb::DbScopeKind::DB_SCOPE_KIND_GLOBAL.into(),
            ..Default::default()
        })
        .into(),
        ..Default::default()
    };
    let saved: pb::SaveConnectionResponse =
        app.0.unary("/fugue.database.v1.DatabaseService/SaveConnection", save_req, Some(DEADLINE)).await.unwrap();
    let conn_id = saved.connection.into_option().unwrap().id;
    let open: pb::OpenSessionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/OpenSession",
            pb::OpenSessionRequest { connection_id: conn_id, ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();

    let browse: pb::BrowseTableResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/BrowseTable",
            pb::BrowseTableRequest {
                session_id: open.session_id.clone(),
                schema: "public".to_owned(),
                table: "users".to_owned(),
                filter: "id > 0".to_owned(),
                sort_column_index: Some(0),
                sort_desc: true,
                ..Default::default()
            },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert_eq!(browse.applied_filter, "id > 0");
    assert!(!browse.no_backslash_escapes);
    assert_eq!(browse.result.into_option().unwrap().rows.len(), 1);

    let count: pb::CountRowsResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/CountRows",
            pb::CountRowsRequest {
                session_id: open.session_id.clone(),
                schema: "public".to_owned(),
                table: "users".to_owned(),
                filter: "id > 0".to_owned(),
                ..Default::default()
            },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert_eq!(count.rows, 7);
    assert!(count.error.as_option().is_none());

    let bad_fk: Result<pb::BrowseTableResponse, CallError> = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/BrowseTable",
            pb::BrowseTableRequest {
                session_id: open.session_id.clone(),
                schema: "public".to_owned(),
                table: "users".to_owned(),
                fk_jump: Some(pb::DbFkJump {
                    source_schema: "public".to_owned(),
                    source_table: "users".to_owned(),
                    foreign_key: "missing".to_owned(),
                    values: vec![pb::DbValue::default()],
                    ..Default::default()
                })
                .into(),
                ..Default::default()
            },
            Some(DEADLINE),
        )
        .await;
    assert_eq!(bad_fk.unwrap_err().code, "invalid_argument");

    let seen = pg.queries.lock().unwrap().clone();
    assert!(seen.iter().any(|q| q == "SELECT * FROM \"public\".\"users\" WHERE (id > 0\n) ORDER BY \"id\" DESC LIMIT 50001"));
    assert!(seen.iter().any(|q| q == "BEGIN READ ONLY"));
    assert!(seen.iter().any(|q| q == "SELECT COUNT(*) FROM \"public\".\"users\" WHERE (id > 0\n)"));

    let _: pb::CloseSessionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/CloseSession",
            pb::CloseSessionRequest { session_id: open.session_id, ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    host.stop().await;
}

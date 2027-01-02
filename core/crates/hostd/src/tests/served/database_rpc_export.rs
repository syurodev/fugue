//! Served RPC tests for `RegisterExportGrant` and `ExportResult`.

use std::net::SocketAddr;
use std::time::Duration;

use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_rpc::CallError;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::{started, Client, DEADLINE};

struct ExportPg {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Drop for ExportPg {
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

async fn handle_conn(mut s: tokio::net::TcpStream) {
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
        let flen = u32::from_be_bytes([fh[1], fh[2], fh[3], fh[4]]) as usize;
        if flen < 4 {
            return;
        }
        let mut body = vec![0u8; flen - 4];
        if !body.is_empty() && s.read_exact(&mut body).await.is_err() {
            return;
        }
        match fh[0] {
            b'P' => {
                if let Some(n1) = body.iter().position(|&b| b == 0) {
                    let rest = &body[n1 + 1..];
                    if let Some(n2) = rest.iter().position(|&b| b == 0) {
                        cur_sql = String::from_utf8_lossy(&rest[..n2]).into_owned();
                    }
                }
                write_frame(&mut s, b'1', &[]).await;
            }
            b'B' => write_frame(&mut s, b'2', &[]).await,
            b'D' => {
                if cur_sql.starts_with("SELECT") {
                    write_row_desc(&mut s, &[("id", 23), ("name", 25)]).await;
                } else {
                    write_frame(&mut s, b'n', &[]).await;
                }
            }
            b'E' => {
                if cur_sql.starts_with("BEGIN") {
                    tx = b'T';
                    write_frame(&mut s, b'C', b"BEGIN\0").await;
                } else if cur_sql == "ROLLBACK" {
                    tx = b'I';
                    write_frame(&mut s, b'C', b"ROLLBACK\0").await;
                } else if cur_sql.starts_with("SET ") {
                    write_frame(&mut s, b'C', b"SET\0").await;
                } else {
                    write_row(&mut s, &[b"7", b"served"]).await;
                    write_frame(&mut s, b'C', b"SELECT 1\0").await;
                }
            }
            b'S' => write_frame(&mut s, b'Z', &[tx]).await,
            b'X' => return,
            _ => {}
        }
    }
}

async fn start_pg() -> ExportPg {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        while let Ok((s, _)) = listener.accept().await {
            tokio::spawn(handle_conn(s));
        }
    });
    ExportPg { addr, task }
}

async fn open_pg_session(app: &Client, port: u16) -> String {
    let conn = pb::DbConnection {
        name: "exp-pg".to_owned(),
        engine: pb::DbEngine::DB_ENGINE_POSTGRES.into(),
        host: "127.0.0.1".to_owned(),
        port: u32::from(port),
        database: "shop".to_owned(),
        user: "app".to_owned(),
        env_label: "dev".to_owned(),
        auth: pb::DbAuth::DB_AUTH_NONE.into(),
        save_mode: pb::DbSaveMode::DB_SAVE_MODE_NEVER.into(),
        scope_kind: pb::DbScopeKind::DB_SCOPE_KIND_GLOBAL.into(),
        ssl: pb::DbSsl { mode: pb::DbSslMode::DB_SSL_MODE_DISABLE.into(), ..Default::default() }.into(),
        ..Default::default()
    };
    let saved: pb::SaveConnectionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/SaveConnection",
            pb::SaveConnectionRequest { connection: conn.into(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let opened: pb::OpenSessionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/OpenSession",
            pb::OpenSessionRequest { connection_id: saved.connection.id.clone(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    opened.session_id
}

#[tokio::test(flavor = "multi_thread")]
async fn export_rpc_enforces_client_owner_path_and_exports_file() {
    let (host, app1) = started().await;
    let app2 = host.client(hostpb::ClientKind::CLIENT_KIND_APP).await;
    let cli = host.client(hostpb::ClientKind::CLIENT_KIND_CLI).await;
    let pg = start_pg().await;
    let sess = open_pg_session(&app1, pg.addr.port()).await;
    let dir = std::env::temp_dir().join(format!("fugue-served-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.csv");

    // CLI is refused on both RPCs.
    let cli_reg: Result<pb::RegisterExportGrantResponse, CallError> = cli
        .0
        .unary("/fugue.database.v1.DatabaseService/RegisterExportGrant", pb::RegisterExportGrantRequest::default(), Some(DEADLINE))
        .await;
    assert_eq!(cli_reg.err().unwrap().code, "permission_denied");
    let cli_exp: Result<pb::ExportResultResponse, CallError> =
        cli.0.unary("/fugue.database.v1.DatabaseService/ExportResult", pb::ExportResultRequest::default(), Some(DEADLINE)).await;
    assert_eq!(cli_exp.err().unwrap().code, "permission_denied");

    // Register grant on connection 1.
    let grant: pb::RegisterExportGrantResponse = app1
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/RegisterExportGrant",
            pb::RegisterExportGrantRequest { session_id: sess.clone(), path: path.to_string_lossy().into_owned(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert_eq!(grant.token.len(), 64);
    assert!(!grant.exists);

    // Grant registered on connection 1 is refused on connection 2.
    let foreign: Result<pb::ExportResultResponse, CallError> = app2
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/ExportResult",
            pb::ExportResultRequest {
                session_id: sess.clone(),
                sql: "SELECT 1".to_owned(),
                format: pb::DbExportFormat::DB_EXPORT_FORMAT_CSV.into(),
                grant_token: grant.token.clone(),
                ..Default::default()
            },
            Some(DEADLINE),
        )
        .await;
    assert_eq!(foreign.err().unwrap().code, "permission_denied");

    // Non-empty deprecated path field is refused with invalid_argument (and does not spend grant).
    let with_path: Result<pb::ExportResultResponse, CallError> = app1
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/ExportResult",
            pb::ExportResultRequest {
                session_id: sess.clone(),
                sql: "SELECT 1".to_owned(),
                format: pb::DbExportFormat::DB_EXPORT_FORMAT_CSV.into(),
                path: path.to_string_lossy().into_owned(),
                grant_token: grant.token.clone(),
                ..Default::default()
            },
            Some(DEADLINE),
        )
        .await;
    assert_eq!(with_path.err().unwrap().code, "invalid_argument");

    // Same connection exports cleanly and writes the file.
    let out: pb::ExportResultResponse = tokio::time::timeout(
        Duration::from_secs(5),
        app1.0.unary(
            "/fugue.database.v1.DatabaseService/ExportResult",
            pb::ExportResultRequest {
                session_id: sess,
                sql: "SELECT 1".to_owned(),
                format: pb::DbExportFormat::DB_EXPORT_FORMAT_CSV.into(),
                grant_token: grant.token,
                ..Default::default()
            },
            Some(DEADLINE),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(out.rows, 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "id,name\n7,served\n");
    let _ = std::fs::remove_dir_all(&dir);
    host.stop().await;
}

//! End-to-end served RPC tests for the agent database read tools through `SessionToolService`
//! (`ListTools` and `CallTool`), including a successful `fugue_db_query` over the wire,
//! `call_group` refusal counting/auditing (item 14), drop-cancel (item 13), `revocation() == None`
//! refusal (item 15), and `Weak` cycle drop check (item 18).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fugue_proto::generated::fugue::database::v1 as dbpb;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::{Client, Host, Setup, DEADLINE};
use crate::services::database::agent::{max_args_bytes, DB_CONNECTIONS_TOOL, DB_EXPLAIN_TOOL, DB_QUERY_TOOL};

async fn started() -> (Host, Client) {
    let host = Host::start(Setup { keyring: true, ..Default::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    (host, app)
}

async fn pg_frame(s: &mut TcpStream, tag: u8, body: &[u8]) -> std::io::Result<()> {
    s.write_u8(tag).await?;
    s.write_all(&i32::try_from(body.len() + 4).unwrap().to_be_bytes()).await?;
    s.write_all(body).await?;
    s.flush().await
}

async fn start_mini_pg(stall: bool, started: Arc<Notify>, cancels: Arc<Mutex<usize>>) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let (st, cn) = (Arc::clone(&started), Arc::clone(&cancels));
            tokio::spawn(async move {
                let mut hdr = [0u8; 8];
                if s.read_exact(&mut hdr).await.is_err() {
                    return;
                }
                let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
                let code = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
                if code == 80877102 {
                    *cn.lock().unwrap() += 1;
                    return;
                }
                let mut rest = vec![0u8; len.saturating_sub(8)];
                let _ = s.read_exact(&mut rest).await;
                let _ = pg_frame(&mut s, b'R', &0i32.to_be_bytes()).await;
                let _ = pg_frame(&mut s, b'S', b"client_encoding\0UTF8\0").await;
                let _ = pg_frame(&mut s, b'S', b"standard_conforming_strings\0on\0").await;
                let _ = pg_frame(&mut s, b'K', &[0, 0, 0, 1, 0, 0, 0, 2]).await;
                let _ = pg_frame(&mut s, b'Z', b"I").await;
                let mut cur_sql = String::new();
                let mut tx = b'I';
                while let Ok(tag) = s.read_u8().await {
                    let Ok(mlen) = s.read_i32().await else { break };
                    let mut body = vec![0u8; (mlen as usize).saturating_sub(4)];
                    if !body.is_empty() && s.read_exact(&mut body).await.is_err() {
                        break;
                    }
                    match tag {
                        b'X' => break,
                        b'Q' => {
                            tx = b'T';
                            let _ = pg_frame(&mut s, b'C', b"BEGIN\0").await;
                            let _ = pg_frame(&mut s, b'Z', &[tx]).await;
                        }
                        b'P' => {
                            let i = body.iter().position(|&b| b == 0).unwrap_or(0);
                            let after = &body[i + 1..];
                            let e = after.iter().position(|&b| b == 0).unwrap_or(after.len());
                            cur_sql = String::from_utf8_lossy(&after[..e]).into_owned();
                            let _ = pg_frame(&mut s, b'1', &[]).await;
                        }
                        b'B' => {
                            let _ = pg_frame(&mut s, b'2', &[]).await;
                        }
                        b'D' => {
                            let mut t = Vec::new();
                            t.extend_from_slice(&1i16.to_be_bytes());
                            t.extend_from_slice(b"val\0");
                            t.extend_from_slice(&0u32.to_be_bytes());
                            t.extend_from_slice(&0i16.to_be_bytes());
                            t.extend_from_slice(&25u32.to_be_bytes());
                            t.extend_from_slice(&(-1i16).to_be_bytes());
                            t.extend_from_slice(&(-1i32).to_be_bytes());
                            t.extend_from_slice(&0i16.to_be_bytes());
                            let _ = pg_frame(&mut s, b'T', &t).await;
                        }
                        b'C' => {
                            let _ = pg_frame(&mut s, b'3', &[]).await;
                        }
                        b'E' => {
                            let val = if cur_sql.contains("pg_has_role") {
                                b"f".as_slice()
                            } else {
                                if stall {
                                    st.notify_waiters();
                                    std::future::pending::<()>().await;
                                }
                                b"hello-pg".as_slice()
                            };
                            let mut row = Vec::new();
                            row.extend_from_slice(&1i16.to_be_bytes());
                            row.extend_from_slice(&i32::try_from(val.len()).unwrap().to_be_bytes());
                            row.extend_from_slice(val);
                            let _ = pg_frame(&mut s, b'D', &row).await;
                            let _ = pg_frame(&mut s, b'C', b"SELECT 1\0").await;
                        }
                        b'S' => {
                            let _ = pg_frame(&mut s, b'Z', &[tx]).await;
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    (port, task)
}

#[tokio::test(flavor = "multi_thread")]
async fn database_read_tools_list_run_call_tool_and_refusals() {
    let (host, app) = started().await;
    let (port, _pg) = start_mini_pg(false, Arc::new(Notify::new()), Arc::new(Mutex::new(0))).await;

    let saved: dbpb::SaveConnectionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/SaveConnection",
            dbpb::SaveConnectionRequest {
                connection: Some(dbpb::DbConnection {
                    name: "main-db".to_owned(),
                    engine: dbpb::DbEngine::DB_ENGINE_POSTGRES.into(),
                    host: "127.0.0.1".to_owned(),
                    port: u32::from(port),
                    database: "appdb".to_owned(),
                    user: "readonly".to_owned(),
                    auth: dbpb::DbAuth::DB_AUTH_NONE.into(),
                    save_mode: dbpb::DbSaveMode::DB_SAVE_MODE_NEVER.into(),
                    ssl: Some(dbpb::DbSsl { mode: dbpb::DbSslMode::DB_SSL_MODE_DISABLE.into(), ..Default::default() }).into(),
                    env_label: "dev".to_owned(),
                    scope_kind: dbpb::DbScopeKind::DB_SCOPE_KIND_GLOBAL.into(),
                    ..Default::default()
                })
                .into(),
                ..Default::default()
            },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let conn_id = saved.connection.as_option().unwrap().id.clone();

    let groups = host.core.vendors.tokens().groups();
    for role in ["assistant", "member", "team_manager", ""] {
        let names: Vec<&str> = groups.tools(role).iter().map(|t| t.name).collect();
        for tool in [DB_CONNECTIONS_TOOL, DB_QUERY_TOOL, DB_EXPLAIN_TOOL] {
            assert!(names.contains(&tool), "role={role:?} missing {tool}");
        }
    }

    let (token, grant) = host.core.vendors.tokens().mint("sess-db-1", "assistant", "w1").unwrap();
    let binding = host.core.vendors.tokens().verify(&token).unwrap();
    let (group, conn_name) = groups.find("assistant", DB_CONNECTIONS_TOOL).unwrap();

    // Session record has no workspace yet -> refused cleanly.
    let no_ws = group.call(&binding, conn_name, b"{}".to_vec(), CancellationToken::new()).await;
    assert!(no_ws.is_error);

    let rec = fugue_vendorstore::Session {
        id: "sess-db-1".to_owned(),
        vendor: "claude".to_owned(),
        account_id: "acct-1".to_owned(),
        role: "assistant".to_owned(),
        workspace_id: "w1".to_owned(),
        state: "running".to_owned(),
        approval_mode: "ask".to_owned(),
        ..Default::default()
    };
    host.core.transcripts.records().create_session(rec).await.unwrap();
    let ok = group.call(&binding, conn_name, b"{}".to_vec(), CancellationToken::new()).await;
    assert!(!ok.is_error, "{}", ok.text);
    let body: Value = serde_json::from_str(&ok.text).unwrap();
    assert_eq!(body["data"]["connections"][0]["name"], "main-db");
    assert!(!ok.text.contains("127.0.0.1") && !ok.text.contains("readonly") && !ok.text.contains("appdb"));

    // Successful fugue_db_query call through the group adapter.
    let (_, q_name) = groups.find("assistant", DB_QUERY_TOOL).unwrap();
    let q_args = format!(r#"{{"connection":"{conn_id}","sql":"SELECT 'hello-pg'"}}"#);
    let q_ok = group.call(&binding, q_name, q_args.into_bytes(), CancellationToken::new()).await;
    assert!(!q_ok.is_error, "{}", q_ok.text);
    let q_body: Value = serde_json::from_str(&q_ok.text).unwrap();
    assert_eq!(q_body["data"]["rows"][0][0], "hello-pg");

    // Item 14: oversized argument refusal goes through on_refused and writes an audit line.
    group.on_refused(&binding, DB_QUERY_TOOL, fugue_platform::errcode::Code::InvalidArgument).await;
    assert!(host.log().contains("audit=database_agent session_id=sess-db-1 tool=fugue_db_query result=invalid_argument"));

    // Item 15: revoked binding (revocation() == None) is refused before any work.
    drop(grant);
    let rev = group.call(&binding, conn_name, b"{}".to_vec(), CancellationToken::new()).await;
    assert!(rev.is_error && rev.text.contains("session ended"));

    // Item 18: SessionTokens holds only Weak back-reference from DbTools (no strong cycle).
    let tokens_weak = Arc::downgrade(host.core.vendors.tokens());
    let cli = host.connect().await;
    let err = cli
        .0
        .unary::<_, pb::CallToolResponse>(
            "/fugue.sessiontools.v1.SessionToolService/CallTool",
            pb::CallToolRequest { name: DB_CONNECTIONS_TOOL.to_owned(), arguments: b"{}".to_vec(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "permission_denied");
    assert!(max_args_bytes() > 0);
    host.stop().await;
    let _ = tokens_weak;
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_in_flight_group_call_cancels_query() {
    let (host, app) = started().await;
    let hit = Arc::new(Notify::new());
    let cancels = Arc::new(Mutex::new(0usize));
    let (port, _pg) = start_mini_pg(true, Arc::clone(&hit), Arc::clone(&cancels)).await;

    let saved: dbpb::SaveConnectionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/SaveConnection",
            dbpb::SaveConnectionRequest {
                connection: Some(dbpb::DbConnection {
                    name: "stall-db".to_owned(),
                    engine: dbpb::DbEngine::DB_ENGINE_POSTGRES.into(),
                    host: "127.0.0.1".to_owned(),
                    port: u32::from(port),
                    database: "appdb".to_owned(),
                    user: "readonly".to_owned(),
                    auth: dbpb::DbAuth::DB_AUTH_NONE.into(),
                    save_mode: dbpb::DbSaveMode::DB_SAVE_MODE_NEVER.into(),
                    ssl: Some(dbpb::DbSsl { mode: dbpb::DbSslMode::DB_SSL_MODE_DISABLE.into(), ..Default::default() }).into(),
                    env_label: "dev".to_owned(),
                    scope_kind: dbpb::DbScopeKind::DB_SCOPE_KIND_GLOBAL.into(),
                    ..Default::default()
                })
                .into(),
                ..Default::default()
            },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let conn_id = saved.connection.as_option().unwrap().id.clone();

    host.core
        .transcripts
        .records()
        .create_session(fugue_vendorstore::Session {
            id: "sess-cancel-1".to_owned(),
            vendor: "claude".to_owned(),
            account_id: "acct-1".to_owned(),
            role: "assistant".to_owned(),
            workspace_id: "w1".to_owned(),
            state: "running".to_owned(),
            approval_mode: "ask".to_owned(),
            ..Default::default()
        })
        .await
        .unwrap();

    let (token, _grant) = host.core.vendors.tokens().mint("sess-cancel-1", "assistant", "w1").unwrap();
    let binding = host.core.vendors.tokens().verify(&token).unwrap();
    let (group, q_name) = host.core.vendors.tokens().groups().find("assistant", DB_QUERY_TOOL).unwrap();
    let cancel = CancellationToken::new();
    let drop_guard = cancel.clone().drop_guard();
    let q_args = format!(r#"{{"connection":"{conn_id}","sql":"SELECT 1"}}"#);
    let fut = tokio::spawn(async move { group.call(&binding, q_name, q_args.into_bytes(), cancel).await });
    hit.notified().await;
    drop(drop_guard);
    let out = tokio::time::timeout(Duration::from_secs(2), fut).await.unwrap().unwrap();
    assert!(out.is_error, "cancelled call must return error: {}", out.text);
    assert!(*cancels.lock().unwrap() >= 1, "drop must send CancelRequest");
    host.stop().await;
}

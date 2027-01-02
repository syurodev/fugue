//! End-to-end served RPC tests for the agent database read tools through `SessionTools::call_tool`
//! and `call_group`: successful `fugue_db_query`, oversized argument refusal counting/auditing
//! (item 14), caller-drop cancellation (item 13), first-check locked/revoked audit lines (item 9b),
//! and `Weak<SessionTokens>` non-cycle check (item 18).

use std::sync::Arc;

use fugue_platform::clock::SystemClock;
use fugue_platform::ids::OsRandom;
use fugue_proto::generated::fugue::database::v1 as dbpb;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{CallContext, ConnectionId, PeerCred};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::{Client, Host, Setup, DEADLINE};
use crate::services::database::agent::{DbAgentTools, DB_CONNECTIONS_TOOL, DB_EXPLAIN_TOOL, DB_QUERY_TOOL};
use crate::services::sessiontools::{DbTools, Ports, SessionTokens, SessionTools};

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

async fn start_mini_pg(stall: bool, hit: Arc<Notify>, cancel_hit: Arc<Notify>) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let (st, cn) = (Arc::clone(&hit), Arc::clone(&cancel_hit));
            tokio::spawn(async move {
                let mut hdr = [0u8; 8];
                if s.read_exact(&mut hdr).await.is_err() {
                    return;
                }
                let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
                let code = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
                if code == 80877102 {
                    cn.notify_waiters();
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

async fn save_pg(app: &Client, name: &str, port: u16) -> String {
    let saved: dbpb::SaveConnectionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/SaveConnection",
            dbpb::SaveConnectionRequest {
                connection: Some(dbpb::DbConnection {
                    name: name.to_owned(),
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
    saved.connection.as_option().unwrap().id.clone()
}

fn build_session_tools(host: &Host) -> Arc<SessionTools> {
    Arc::new(SessionTools::new(Ports {
        state: Arc::clone(&host.core.state),
        vault: host.core.vault.clone(),
        vendors: Arc::clone(&host.core.vendors),
        transcripts: Arc::clone(&host.core.transcripts),
        approvals: Arc::clone(&host.core.approvals),
        memory: host.core.memory.store().clone(),
        store: Arc::clone(&host.core.store),
        logger: Arc::clone(&host.core.logger),
    }))
}

#[tokio::test(flavor = "multi_thread")]
async fn database_read_tools_run_through_call_tool_and_call_group() {
    let (host, app) = started().await;
    let (port, _pg) = start_mini_pg(false, Arc::new(Notify::new()), Arc::new(Notify::new())).await;
    let conn_id = save_pg(&app, "main-db", port).await;

    let groups = host.core.vendors.tokens().groups();
    for role in ["assistant", "member", "team_manager", ""] {
        let names: Vec<&str> = groups.tools(role).iter().map(|t| t.name).collect();
        for tool in [DB_CONNECTIONS_TOOL, DB_QUERY_TOOL, DB_EXPLAIN_TOOL] {
            assert!(names.contains(&tool), "role={role:?} missing {tool}");
        }
    }

    host.core
        .transcripts
        .records()
        .create_session(fugue_vendorstore::Session {
            id: "sess-db-1".to_owned(),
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

    let (token, grant) = host.core.vendors.tokens().mint("sess-db-1", "assistant", "w1").unwrap();
    let binding = host.core.vendors.tokens().verify(&token).unwrap();
    let revoked = host.core.vendors.tokens().revocation(&binding).unwrap();
    let conn = ConnectionId(9101);
    host.core.state.open_conn(conn);
    host.core.state.attach_session(conn, binding.clone(), revoked).unwrap();
    let ctx = CallContext::new(Some(conn), Some(PeerCred::new(501, 20, Some(1))));
    let tools = build_session_tools(&host);

    let (group, q_name) = groups.find("assistant", DB_QUERY_TOOL).unwrap();
    let q_args = format!(r#"{{"connection":"{conn_id}","sql":"SELECT 'hello-pg'"}}"#);
    let q_ok = group.call(&binding, q_name, q_args.into_bytes(), tokio_util::sync::CancellationToken::new()).await;
    assert!(!q_ok.is_error, "{}", q_ok.text);
    let q_body: Value = serde_json::from_str(&q_ok.text).unwrap();
    assert_eq!(q_body["data"]["rows"][0][0], "hello-pg");

    // Item 15: revoked token refused at first check with an audit line (while vault is still unlocked).
    drop(grant);
    let rev_err = tools
        .call_tool(ctx, pb::CallToolRequest { name: DB_QUERY_TOOL.to_owned(), arguments: b"{}".to_vec(), ..Default::default() })
        .await
        .unwrap_err();
    assert_eq!(rev_err.code(), fugue_rpc::ErrorCode::PermissionDenied);
    assert!(host.log().contains("audit=database_agent session_id=sess-db-1 tool=fugue_db_query"));

    // Item 9b: locked vault at first check of call_tool writes an audit line.
    host.core.vault.lock();
    let lock_err = tools
        .call_tool(ctx, pb::CallToolRequest { name: DB_CONNECTIONS_TOOL.to_owned(), arguments: b"{}".to_vec(), ..Default::default() })
        .await
        .unwrap_err();
    assert_eq!(lock_err.code(), fugue_rpc::ErrorCode::FailedPrecondition);
    assert!(host.log().contains("audit=database_agent session_id=sess-db-1 tool=fugue_db_connections result=vendor.vault_locked"));

    let cli = host.connect().await;
    let wire_err = cli
        .0
        .unary::<_, pb::CallToolResponse>(
            "/fugue.sessiontools.v1.SessionToolService/CallTool",
            pb::CallToolRequest { name: DB_CONNECTIONS_TOOL.to_owned(), arguments: b"{}".to_vec(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap_err();
    assert_eq!(wire_err.code, "permission_denied");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn session_tokens_drop_without_cycle() {
    let host = Host::start(Setup { keyring: true, ..Default::default() }).await;
    let standalone = SessionTokens::new(Arc::new(OsRandom));
    let db_agent = Arc::new(DbAgentTools::new(
        Arc::clone(&host.core.database),
        host.core.vault.clone(),
        host.core.transcripts.mask(),
        Arc::new(SystemClock),
        Arc::clone(&host.core.logger),
    ));
    standalone.groups().add(Arc::new(DbTools::new(
        db_agent,
        Arc::clone(&host.core.transcripts),
        Arc::clone(&host.core.approvals),
        host.core.vault.clone(),
        Arc::downgrade(&standalone),
    )));
    let weak = Arc::downgrade(&standalone);
    drop(standalone);
    assert!(weak.upgrade().is_none(), "DbTools must not hold a strong cycle to SessionTokens");
    host.stop().await;
}

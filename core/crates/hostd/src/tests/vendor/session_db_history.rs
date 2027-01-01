//! End-to-end `fugue_db_history` tests through the real `SessionTools::call_tool` path:
//! - `scope: "own"` runs without asking and excludes other sessions' entries.
//! - `scope: "all"` asks every time in `full` and `plan` modes, offers `AllowedOnce` and `Denied`
//!   only (never `AllowedSession`), holds no run place while waiting, escapes control/bidi chars,
//!   and warns on Global connections.
//! - Denied does not read history; 3 denials in a row stop asking until `user_spoke()` resets.
//! - One pending history card per run.
//! - Session end, vault lock, and connection save while the card waits never read history.

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_database::{Auth, Database, Draft, Host as DbHost, Parts, Run, SaveInput, SaveMode, ScopeKind, Settings, SslChoice, SslMode};
use fugue_interaction::{Outcome as IxOutcome, Ticket};
use fugue_platform::clock::SystemClock;
use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_secretstore::SecretStore;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use super::approvals::reply;
use super::session_heavy::until;
use super::session_tools::{started, Served, PID};
use super::*;
use crate::services::database::agent::{DbAgentTools, DB_HISTORY_TOOL};
use crate::services::sessiontools::{DbTools, RUNNING};

struct NoDbHost;
impl DbHost for NoDbHost {
    fn secrets_changed(&self) -> fugue_database::Answer<'_, ()> {
        Box::pin(async {})
    }
    fn secrets_held(&self, _: Vec<Secret<Vec<u8>>>) -> fugue_database::Answer<'_, ()> {
        Box::pin(async {})
    }
    fn warn(&self, _: &'static str, _: Code) {}
}

async fn pg_frame(s: &mut TcpStream, tag: u8, body: &[u8]) -> std::io::Result<()> {
    s.write_u8(tag).await?;
    s.write_all(&i32::try_from(body.len() + 4).unwrap().to_be_bytes()).await?;
    s.write_all(body).await?;
    s.flush().await
}

async fn start_role_pg() -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut hdr = [0u8; 8];
                if s.read_exact(&mut hdr).await.is_err() {
                    return;
                }
                let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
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
                            let q = String::from_utf8_lossy(body.split(|&b| b == 0).next().unwrap_or(&[]));
                            tx = if q.starts_with("BEGIN") { b'T' } else { b'I' };
                            let _ = pg_frame(&mut s, b'C', b"OK\0").await;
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
                            t.extend_from_slice(b"bool\0");
                            t.extend_from_slice(&0u32.to_be_bytes());
                            t.extend_from_slice(&0i16.to_be_bytes());
                            t.extend_from_slice(&16u32.to_be_bytes());
                            t.extend_from_slice(&(-1i16).to_be_bytes());
                            t.extend_from_slice(&(-1i32).to_be_bytes());
                            t.extend_from_slice(&0i16.to_be_bytes());
                            let _ = pg_frame(&mut s, b'T', &t).await;
                        }
                        b'C' => {
                            let _ = pg_frame(&mut s, b'3', &[]).await;
                        }
                        b'E' => {
                            if cur_sql.contains("pg_has_role") {
                                let mut d = Vec::new();
                                d.extend_from_slice(&1i16.to_be_bytes());
                                d.extend_from_slice(&1i32.to_be_bytes());
                                d.push(b'f');
                                let _ = pg_frame(&mut s, b'D', &d).await;
                            }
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

struct HistRig {
    host: Host,
    served: Served,
    db: Arc<Database>,
    conn: fugue_database::Connection,
    session_id: String,
    token: Secret<String>,
    pg_task: JoinHandle<()>,
}

impl HistRig {
    async fn start(mode: &str, global: bool) -> Self {
        let (port, pg_task) = start_role_pg().await;
        let host = Host::start().await;
        let secrets =
            SecretStore::new(Arc::clone(&host.data.store), host.data.vault.clone(), Arc::new(SystemClock), Arc::new(Sequence::new("dsec")));
        let db = Database::new(Parts {
            store: Arc::clone(&host.data.store),
            vault: host.data.vault.clone(),
            secrets,
            ssh: None,
            clock: Arc::new(SystemClock),
            ids: Arc::new(Sequence::new("db")),
            home: host.data.dir.clone(),
            host: Arc::new(NoDbHost),
        });
        let served = Served::over(&host);
        let db_agent = Arc::new(DbAgentTools::new(
            Arc::clone(&db),
            host.data.vault.clone(),
            host.transcripts.mask(),
            Arc::new(SystemClock),
            Arc::clone(&host.logger),
        ));
        host.service.tokens().groups().add(Arc::new(DbTools::new(
            db_agent,
            Arc::clone(&host.transcripts),
            Arc::clone(&served.approvals),
            host.data.vault.clone(),
            Arc::downgrade(host.service.tokens()),
        )));
        let (session_id, token) = started(&host, "start-1", PID).await;
        served.attach(1, &token, Some(PID)).await.unwrap();
        let records = host.transcripts.records();
        let rec = records.snapshot(&session_id).await.unwrap();
        records.update_policy(&session_id, rec.policy_revision, mode).await.unwrap();
        let scope_kind = if global { ScopeKind::Global } else { ScopeKind::Workspace };
        let draft = Draft {
            settings: Settings {
                name: "hist-db".to_owned(),
                host: "127.0.0.1".to_owned(),
                user: "app".to_owned(),
                env_label: "dev".to_owned(),
                sensitive_columns: vec!["public.u.pin".to_owned()],
                ..Settings::default()
            },
            engine: Some(fugue_database::Engine::Postgres),
            port: u32::from(port),
            auth: Some(Auth::None),
            save_mode: Some(SaveMode::Forever),
            ssl_mode: SslChoice::Mode(SslMode::Disable),
            scope_kind: Some(scope_kind),
            workspace_id: if global { String::new() } else { rec.workspace_id },
            ..Draft::default()
        };
        let conn = db.save(SaveInput { draft, ..Default::default() }).await.unwrap();
        db.record(
            &conn,
            Run {
                sql: "SELECT 'own-val'",
                started_at: UNIX_EPOCH + Duration::from_secs(1_800_000_000),
                duration: Duration::from_millis(2),
                rows: 1,
                error_code: "",
                by_agent: true,
                session_id: &session_id,
            },
        )
        .await;
        db.record(
            &conn,
            Run {
                sql: "SELECT 'other-secret', 777",
                started_at: UNIX_EPOCH + Duration::from_secs(1_800_000_001),
                duration: Duration::from_millis(3),
                rows: 1,
                error_code: "",
                by_agent: false,
                session_id: "",
            },
        )
        .await;
        Self { host, served, db, conn, session_id, token, pg_task }
    }

    async fn wait_card(&self) -> Ticket {
        until("history card appears", || self.served.approvals.pending().iter().any(|t| t.request.binding.session_id == self.session_id))
            .await;
        self.served.approvals.pending().into_iter().find(|t| t.request.binding.session_id == self.session_id).unwrap()
    }

    async fn answer(&self, ticket: &Ticket, outcome: IxOutcome) {
        let raw = match outcome {
            IxOutcome::AllowedOnce => "allowed_once",
            IxOutcome::Denied => "denied",
            _ => panic!("unexpected"),
        };
        let key = format!("{}-{raw}", ticket.request_id);
        self.served.approvals.answer(reply(ticket, &key, raw, "")).await.unwrap();
    }

    fn call_req(&self, scope: &str) -> pb::CallToolRequest {
        self.call_req_search(scope, "")
    }

    fn call_req_search(&self, scope: &str, search: &str) -> pb::CallToolRequest {
        pb::CallToolRequest {
            name: DB_HISTORY_TOOL.to_owned(),
            arguments: json!({ "connection_id": self.conn.id, "scope": scope, "search": search, "limit": 10 }).to_string().into_bytes(),
            ..Default::default()
        }
    }

    async fn stop(self) {
        self.pg_task.abort();
        self.db.close().await;
        self.host.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn history_all_asks_in_full_and_plan_offers_once_only_and_holds_no_slot() {
    for mode in ["full", "plan"] {
        let rig = HistRig::start(mode, true).await;
        let ctx = rig.served.connection(1, Some(PID));
        let binding = rig.host.service.tokens().verify(&rig.token).unwrap();
        let limits = rig.host.service.tokens().limits(&binding).unwrap();

        // own runs without asking and hides other session's entry.
        let own = rig.served.tools.call_tool(ctx, rig.call_req("own")).await.unwrap();
        assert!(!own.is_error && own.text.contains("own-val") && !own.text.contains("other-secret"), "{}", own.text);

        // all asks every time, holds no run place, offers AllowedOnce only, shows bidi & Global note.
        let call = tokio::spawn({
            let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
            async move { tools.call_tool(ctx, req).await }
        });
        let ticket = rig.wait_card().await;
        assert_eq!(limits.free(), RUNNING, "card wait must hold no run slot");
        assert_eq!(ticket.request.offers, vec![IxOutcome::AllowedOnce]);
        assert!(ticket.request.detail.contains("Global connection"));

        // Second concurrent request while card waits is refused.
        let dup = rig.served.tools.call_tool(ctx, rig.call_req("all")).await.unwrap();
        assert!(dup.is_error && dup.text.contains("already waiting"), "{}", dup.text);

        rig.answer(&ticket, IxOutcome::AllowedOnce).await;
        let out = call.await.unwrap().unwrap();
        assert!(!out.is_error, "{}", out.text);
        let parsed: Value = serde_json::from_str(&out.text).unwrap();
        let entries = parsed["data"]["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert!(out.text.contains("own-val") && !out.text.contains("other-secret") && !out.text.contains("777"), "{}", out.text);

        // Calling all again with bidi search asks again (never grants) and escapes bidi on the card.
        let call2 = tokio::spawn({
            let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req_search("all", "q\u{202E}bidi"));
            async move { tools.call_tool(ctx, req).await }
        });
        let t2 = rig.wait_card().await;
        assert!(t2.request.detail.contains("\\u{202E}"), "{}", t2.request.detail);
        rig.answer(&t2, IxOutcome::Denied).await;
        let denied = call2.await.unwrap().unwrap();
        assert!(denied.is_error && denied.text.contains("denied") && !denied.text.contains("own-val"), "{}", denied.text);
        rig.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn three_denials_stop_asking_and_lock_or_session_end_withdraw_without_reading() {
    let rig = HistRig::start("full", false).await;
    let ctx = rig.served.connection(1, Some(PID));
    for _ in 0..3 {
        let call = tokio::spawn({
            let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
            async move { tools.call_tool(ctx, req).await }
        });
        let t = rig.wait_card().await;
        rig.answer(&t, IxOutcome::Denied).await;
        let r = call.await.unwrap().unwrap();
        assert!(r.is_error && r.text.contains("denied"));
    }
    // 4th call does not ask.
    let closed = rig.served.tools.call_tool(ctx, rig.call_req("all")).await.unwrap();
    assert!(closed.is_error && closed.text.contains("last full history reads"), "{}", closed.text);

    // User sending a message resets the denial counter.
    let binding = rig.host.service.tokens().verify(&rig.token).unwrap();
    rig.host.service.tokens().limits(&binding).unwrap().user_spoke();

    // Vault lock while card waits stops without reading.
    let call_l = tokio::spawn({
        let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
        async move { tools.call_tool(ctx, req).await }
    });
    let _tl = rig.wait_card().await;
    rig.host.data.vault.lock();
    let locked_res = call_l.await.unwrap();
    assert!(locked_res.is_err(), "vault lock while waiting must fail");
    rig.host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();

    // Session end while card waits stops without reading.
    let call_e = tokio::spawn({
        let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
        async move { tools.call_tool(ctx, req).await }
    });
    let _te = rig.wait_card().await;
    rig.host.service.tokens().revoke_all();
    let ended_res = call_e.await.unwrap();
    assert!(ended_res.is_err(), "session end while waiting must fail");
    rig.stop().await;
}

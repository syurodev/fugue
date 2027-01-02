//! Second-round unit tests for PR #796:
//! - MUST 4: 600 inaccessible schemas stay within 32 KiB (unfiltered and filtered).
//! - MUST 2 & vault recheck: save or vault lock during `scope: "all"` / `scope: "own"` history reads
//!   discards the whole result.
//! - SHOULD 7: ticket `pending_runs` keyed by ticket id (stale drop/resolve does not clear active slot).

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_database::{
    AgentSchemaData, AgentSchemaResult, Auth, Engine, Ident, Run, SaveInput, SchemaInfo, SchemaList, ScopeKind, SslChoice, SslMode,
    Warning, WARN_PERMISSION_DENIED,
};
use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;
use futures::FutureExt;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

use super::super::super::history::{visible_control_bidi, HistoryArgs, TicketState, DB_HISTORY_TOOL};
use super::super::super::schema_format::format_schema;
use super::super::{caller, rig, save_draft};

fn make_inaccessible_schemas() -> SchemaList {
    let mut schemas = Vec::with_capacity(600);
    let mut warnings = Vec::with_capacity(600);
    for i in 0..600 {
        let name = format!("restricted_schema_{i:04}");
        let mut s = SchemaInfo::default();
        s.name = Ident { name: name.clone(), display: name.clone() };
        s.accessible = false;
        schemas.push(s);
        warnings.push(Warning { code: WARN_PERMISSION_DENIED.to_owned(), schema: name, object: String::new() });
    }
    SchemaList { schemas, warnings, database: "postgres".to_owned() }
}

#[test]
fn format_schemas_drops_per_schema_permission_warnings_and_stays_under_32k() {
    let res_all = AgentSchemaResult { data: AgentSchemaData::Schemas(make_inaccessible_schemas()), role_note: None };
    let (txt_all, val_all) = format_schema(res_all, "", 32 * 1024);
    assert!(txt_all.len() <= 32 * 1024, "unfiltered len={}", txt_all.len());
    assert!(!val_all["data"]["schemas"].as_array().unwrap().is_empty(), "must include schemas: {val_all}");
    assert!(val_all["data"]["warnings"].as_array().unwrap().is_empty(), "per-schema permission_denied warnings must be dropped");

    let res_flt = AgentSchemaResult { data: AgentSchemaData::Schemas(make_inaccessible_schemas()), role_note: None };
    let (txt_flt, val_flt) = format_schema(res_flt, "0042", 32 * 1024);
    assert!(txt_flt.len() <= 32 * 1024, "filtered len={}", txt_flt.len());
    assert_eq!(val_flt["data"]["schemas"].as_array().unwrap().len(), 1);
}

async fn pg_frame(s: &mut TcpStream, tag: u8, body: &[u8]) -> std::io::Result<()> {
    s.write_u8(tag).await?;
    s.write_all(&i32::try_from(body.len() + 4).unwrap().to_be_bytes()).await?;
    s.write_all(body).await?;
    s.flush().await
}

async fn start_role_pg() -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut hdr = [0u8; 8];
                if s.read_exact(&mut hdr).await.is_err() {
                    return;
                }
                let code = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
                if code == 80877102 {
                    let mut rest = [0u8; 8];
                    let _ = s.read_exact(&mut rest).await;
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

fn pg_local_draft(port: u16) -> fugue_database::Draft {
    let mut d = save_draft("hist-recheck", ScopeKind::Workspace, "w1");
    d.settings.host = "127.0.0.1".to_owned();
    d.engine = Some(Engine::Postgres);
    d.auth = Some(Auth::None);
    d.port = u32::from(port);
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d
}

#[tokio::test]
async fn history_rechecks_connection_and_vault_after_read() {
    let (port, pg_task) = start_role_pg().await;
    let r = rig("partb-recheck").await;
    let c = r.db.save(SaveInput { draft: pg_local_draft(port), ..Default::default() }).await.unwrap();
    let me = caller("sess-me", "w1", "");

    r.db.record(
        &c,
        Run {
            sql: "SELECT 'alpha_lit'",
            started_at: UNIX_EPOCH + Duration::from_secs(1_800_000_000),
            duration: Duration::from_millis(1),
            rows: 1,
            error_code: "",
            by_agent: true,
            session_id: "sess-me",
        },
    )
    .await;
    r.db.record(
        &c,
        Run {
            sql: "SELECT 'other_lit'",
            started_at: UNIX_EPOCH + Duration::from_secs(1_800_000_001),
            duration: Duration::from_millis(1),
            rows: 1,
            error_code: "",
            by_agent: false,
            session_id: "sess-other",
        },
    )
    .await;

    // MUST 2: save adding a sensitive pattern during scope="all" read discards the result.
    let args = HistoryArgs { connection_id: c.id.clone(), search: String::new(), limit: 10, scope_all: true };
    let tid = r.tools.tickets().create_pending("run-r1", "sess-me", args.clone(), &c).unwrap();
    r.tools.tickets().resolve(&tid, TicketState::Approved);
    let (db_h, cid_h) = (Arc::clone(&r.db), c.id.clone());
    r.tools
        .set_after_history_read_hook(Box::new(move || {
            async move {
                let mut upd = pg_local_draft(port);
                upd.id = cid_h;
                upd.settings.sensitive_columns = vec!["public.users.pin".to_owned()];
                db_h.save(SaveInput { draft: upd, ..Default::default() }).await.unwrap();
            }
            .boxed()
        }))
        .await;
    // Also test stale ticket drop/resolve does not clear a newer run's slot (SHOULD 7).
    let tid_old = r.tools.tickets().create_pending("run-slot", "sess-me", args.clone(), &c).unwrap();
    r.tools.tickets().resolve(&tid_old, TicketState::Denied);
    let tid_new = r.tools.tickets().create_pending("run-slot", "sess-me", args.clone(), &c).unwrap();
    r.tools.tickets().drop_ticket(&tid_old);
    let dup = r.tools.tickets().create_pending("run-slot", "sess-me", args, &c);
    assert!(dup.is_err(), "dropping stale ticket must not clear active run slot");
    r.tools.tickets().drop_ticket(&tid_new);

    let err_all = r.tools.execute_history_with_ticket(&me, &tid, CancellationToken::new()).await;
    assert!(
        err_all.is_error && err_all.content.contains("connection changed") && !err_all.content.contains("other_lit"),
        "all: {err_all:?}"
    );

    // MUST 2: save during scope="own" read discards the result.
    let c2 = r.db.get(&c.id, "w1").await.unwrap();
    let (db_h2, cid_h2) = (Arc::clone(&r.db), c2.id.clone());
    r.tools
        .set_after_history_read_hook(Box::new(move || {
            async move {
                let mut upd = pg_local_draft(port);
                upd.id = cid_h2;
                upd.settings.sensitive_columns = vec!["public.users.pin".to_owned(), "public.users.ssn".to_owned()];
                db_h2.save(SaveInput { draft: upd, ..Default::default() }).await.unwrap();
            }
            .boxed()
        }))
        .await;
    let raw_own = json!({ "connection_id": c2.id, "scope": "own", "limit": 10 }).to_string();
    let err_own = r.tools.call(&me, DB_HISTORY_TOOL, raw_own.as_bytes(), CancellationToken::new()).await;
    assert!(
        err_own.is_error && err_own.content.contains("connection changed") && !err_own.content.contains("alpha_lit"),
        "own: {err_own:?}"
    );

    // Vault lock during history read discards the result.
    let c3 = r.db.get(&c.id, "w1").await.unwrap();
    let args3 = HistoryArgs { connection_id: c3.id.clone(), search: String::new(), limit: 10, scope_all: true };
    let tid3 = r.tools.tickets().create_pending("run-r3", "sess-me", args3, &c3).unwrap();
    r.tools.tickets().resolve(&tid3, TicketState::Approved);
    let vault_h = r.vault.clone();
    r.tools
        .set_after_history_read_hook(Box::new(move || {
            async move {
                vault_h.lock();
            }
            .boxed()
        }))
        .await;
    let err_lk = r.tools.execute_history_with_ticket(&me, &tid3, CancellationToken::new()).await;
    assert!(
        err_lk.is_error
            && err_lk.result_code == Code::FailedPrecondition.as_str()
            && err_lk.content.contains("vault locked")
            && !err_lk.content.contains("alpha_lit"),
        "lock: {err_lk:?}"
    );
    r.vault.unlock(Secret::new(b"master-pw".to_vec())).await.unwrap();
    pg_task.abort();
}

#[test]
fn format_schemas_caps_warnings_to_quarter_of_max_bytes() {
    let schemas: Vec<SchemaInfo> = (0..10)
        .map(|i| {
            let name = format!("public_{i:02}");
            let mut s = SchemaInfo::default();
            s.name = Ident { name: name.clone(), display: name };
            s.accessible = true;
            s
        })
        .collect();
    let warnings: Vec<Warning> = (0..400)
        .map(|i| Warning { code: "catalog_warning".to_owned(), schema: format!("schema_{i:04}"), object: format!("object_{i:04}") })
        .collect();
    let max_bytes = 32 * 1024;
    let res =
        AgentSchemaResult { data: AgentSchemaData::Schemas(SchemaList { schemas, warnings, database: "app".to_owned() }), role_note: None };
    let (txt, val) = format_schema(res, "", max_bytes);
    assert!(txt.len() <= max_bytes, "len={}", txt.len());
    let kept_warnings = val["data"]["warnings"].as_array().unwrap();
    let warn_bytes = serde_json::to_vec(kept_warnings).unwrap().len();
    assert!(warn_bytes <= max_bytes / 4, "warn_bytes={warn_bytes} > {}", max_bytes / 4);
    assert!(kept_warnings.len() < 400, "expected warnings to be capped, got {}", kept_warnings.len());
    assert_eq!(val["data"]["schemas"].as_array().unwrap().len(), 10);
    assert_eq!(val["data"]["truncated"], json!(true));
    assert!(!val["data"]["note"].as_str().unwrap_or("").is_empty(), "expected truncation note: {val}");
}

#[tokio::test]
async fn audit_refusal_only_writes_audit_without_charging_rate_limit() {
    let r = rig("audit-only").await;
    let c = caller("sess-audit-only", "w1", "");
    for _ in 0..35 {
        r.tools.audit_refusal_only(&c, DB_HISTORY_TOOL, Code::DatabaseAgentRefused);
    }
    let content = std::fs::read_to_string(r.logger.path()).unwrap();
    let lines: Vec<&str> = content.lines().filter(|l| l.contains("audit=database_agent")).collect();
    assert_eq!(lines.len(), 35, "expected 35 audit lines: {content}");
    for line in &lines {
        assert!(
            line.contains("session_id=sess-audit-only")
                && line.contains("tool=fugue_db_history")
                && line.contains("result=database.agent_refused"),
            "{line}"
        );
    }

    let res = r.tools.call(&c, "fugue_db_connections", b"{}", CancellationToken::new()).await;
    assert_ne!(res.result_code, Code::DatabaseAgentRateLimited.as_str(), "audit_refusal_only must not charge rate limit: {res:?}");
}

#[test]
fn visible_control_bidi_escapes_additional_format_and_tag_chars() {
    let cases = [
        ("\u{061C}", "\\u{061C}"),
        ("\u{180E}", "\\u{180E}"),
        ("\u{2060}\u{2061}\u{2062}\u{2063}\u{2064}", "\\u{2060}\\u{2061}\\u{2062}\\u{2063}\\u{2064}"),
        ("\u{E0000}\u{E0001}\u{E0041}\u{E007F}", "\\u{E0000}\\u{E0001}\\u{E0041}\\u{E007F}"),
        // Unchanged cases and adjacent non-target code points.
        ("plain ascii 123 - café 日本語", "plain ascii 123 - café 日本語"),
        ("\u{061B}", "\u{061B}"),
        ("\u{2065}", "\u{2065}"),
        ("\u{E0080}", "\u{E0080}"),
    ];
    for (input, expected) in cases {
        assert_eq!(visible_control_bidi(input), expected, "input={input:?}");
    }
}

//! CI-runnable fake PostgreSQL v3 tests for FUG-731 part A review fixes:
//! - Item 3: stale connection record (uses lease's label and sensitive patterns)
//! - Item 6: acquire/role/BEGIN/stmt stalls cancelled by vault lock or session end; slot cap of 8
//! - Item 7: mask error before 1 KiB cut; withhold truncated >2 KiB errors and >1 KiB notices
//! - Items 9 & 10: row/byte cap sends CancelRequest, skips drain, keeps read rows on later error
//! - Item 12: single wide row shrinks to fit or explains why
//! - Item 16: redacted cell uses the masked column name
//! - Item 19: row cell-count mismatch is refused

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::draft;
use crate::agent::{AgentCall, AgentLimits, AgentTextMask};
use crate::{Auth, ScopeKind, SslChoice, SslMode};

#[path = "agent_fake_pg_b2.rs"]
mod b2_cases;
#[path = "agent_fake_pg_b.rs"]
mod b_cases;
#[path = "agent_fake_pg_cases.rs"]
mod cases;
#[path = "agent_fake_pg_debt.rs"]
mod debt_cases;
#[path = "agent_fake_pg_wire.rs"]
mod wire;

use wire::{
    describe_table_sql, execute_table_sql, finish_startup_auth, send_data_row, send_err, send_err_code, send_notice, send_param,
    send_row_desc, send_row_desc_src, write_frame, TableFixture,
};

const CANCEL_CODE: u32 = 80877102;
const WS: &str = "ws-agent-fake";

#[derive(Clone, Copy, PartialEq, Eq)]
enum StallAt {
    None,
    Role,
    Begin,
    Explain,
    Stmt,
    Catalog,
    CurrentDb,
}

#[derive(Default)]
struct Obs {
    cancels: usize,
    closes: usize,
    conns: usize,
    simple_queries: Vec<String>,
    jit_attempts: usize,
    jit_rollbacks: usize,
}

struct FakeCfg {
    stall: StallAt,
    auth_fail: bool,
    expect_md5: Option<String>,
    untrusted_scs: bool,
    role_powerful: bool,
    role_powerful_flag: Option<Arc<AtomicBool>>,
    jit_unsupported: bool,
    server_version: String,
    schema_comment: Option<String>,
    table_fixture: Option<TableFixture>,
    stmt_err: Option<String>,
    stmt_notice: Option<String>,
    col_name: String,
    col_count: usize,
    col_source: (u32, i16),
    explain_json: Option<String>,
    plan_rels_rows: Vec<Vec<Option<String>>>,
    source_rows: Vec<Vec<Option<String>>>,
    rows: Vec<Vec<Option<String>>>,
    error_after_row: Option<usize>,
    started: Arc<Notify>,
    release: Arc<Notify>,
    obs: Arc<Mutex<Obs>>,
}

impl Default for FakeCfg {
    fn default() -> Self {
        Self {
            stall: StallAt::None,
            auth_fail: false,
            expect_md5: None,
            untrusted_scs: false,
            role_powerful: false,
            role_powerful_flag: None,
            jit_unsupported: false,
            server_version: "17.2 fake".to_owned(),
            schema_comment: None,
            table_fixture: None,
            stmt_err: None,
            stmt_notice: None,
            col_name: "secret_col".to_owned(),
            col_count: 1,
            col_source: (0, 0),
            explain_json: None,
            plan_rels_rows: Vec::new(),
            source_rows: Vec::new(),
            rows: vec![vec![Some("v1".to_owned())]],
            error_after_row: None,
            started: Arc::new(Notify::new()),
            release: Arc::new(Notify::new()),
            obs: Arc::new(Mutex::new(Obs::default())),
        }
    }
}

struct FakeSrv {
    addr: SocketAddr,
    obs: Arc<Mutex<Obs>>,
    task: JoinHandle<()>,
}

impl Drop for FakeSrv {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn handle_fake(mut s: TcpStream, cfg: Arc<FakeCfg>, pid: i32) -> std::io::Result<()> {
    let mut hdr = [0u8; 8];
    s.read_exact(&mut hdr).await?;
    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
    let code = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    if code == CANCEL_CODE {
        let mut rest = [0u8; 8];
        s.read_exact(&mut rest).await?;
        cfg.obs.lock().unwrap().cancels += 1;
        return Ok(());
    }
    if len > 8 {
        let mut rest = vec![0u8; len - 8];
        s.read_exact(&mut rest).await?;
    }
    cfg.obs.lock().unwrap().conns += 1;
    if !finish_startup_auth(&mut s, cfg.auth_fail, cfg.expect_md5.as_deref()).await? {
        return Ok(());
    }
    send_param(&mut s, "client_encoding", "UTF8").await?;
    send_param(&mut s, "standard_conforming_strings", if cfg.untrusted_scs { "off" } else { "on" }).await?;
    let mut bkd = [0u8; 8];
    bkd[..4].copy_from_slice(&pid.to_be_bytes());
    bkd[4..].copy_from_slice(&(pid + 7).to_be_bytes());
    write_frame(&mut s, b'K', &bkd).await?;
    write_frame(&mut s, b'Z', b"I").await?;

    let mut cur_sql = String::new();
    let mut cursor = 0usize;
    let mut tx = b'I';
    let mut skip_until_sync = false;
    while let Ok(tag) = s.read_u8().await {
        let mlen = s.read_i32().await? as usize;
        let mut body = vec![0u8; mlen.saturating_sub(4)];
        if !body.is_empty() {
            s.read_exact(&mut body).await?;
        }
        match tag {
            b'X' => break,
            b'Q' => {
                let q = String::from_utf8_lossy(body.split(|&b| b == 0).next().unwrap_or(&[])).into_owned();
                cfg.obs.lock().unwrap().simple_queries.push(q.clone());
                if q.contains("ROLLBACK TO SAVEPOINT fugue_cat") {
                    cfg.obs.lock().unwrap().jit_rollbacks += 1;
                }
                if q.contains("statement_timeout") && cfg.stall == StallAt::Begin {
                    cfg.started.notify_waiters();
                    cfg.release.notified().await;
                }
                if q.starts_with("SELECT 1") {
                    send_row_desc(&mut s, "?column?").await?;
                    send_data_row(&mut s, &[Some("1".to_owned())]).await?;
                    write_frame(&mut s, b'C', b"SELECT 1\0").await?;
                    write_frame(&mut s, b'Z', &[tx]).await?;
                    continue;
                }
                if q.starts_with("SHOW server_version") {
                    send_row_desc(&mut s, "server_version").await?;
                    send_data_row(&mut s, &[Some(cfg.server_version.clone())]).await?;
                    write_frame(&mut s, b'C', b"SHOW\0").await?;
                    write_frame(&mut s, b'Z', &[tx]).await?;
                    continue;
                }
                if q.starts_with("BEGIN") || q.starts_with("ROLLBACK TO SAVEPOINT") {
                    tx = b'T';
                } else if q.starts_with("ROLLBACK") || q.starts_with("COMMIT") {
                    tx = b'I';
                }
                write_frame(&mut s, b'C', b"BEGIN\0").await?;
                write_frame(&mut s, b'Z', &[tx]).await?;
            }
            b'P' if !skip_until_sync => {
                let first = body.iter().position(|&b| b == 0).unwrap_or(0);
                let after = &body[first + 1..];
                let q_end = after.iter().position(|&b| b == 0).unwrap_or(after.len());
                cur_sql = String::from_utf8_lossy(&after[..q_end]).into_owned();
                cursor = 0;
                write_frame(&mut s, b'1', &[]).await?;
            }
            b'B' if !skip_until_sync => write_frame(&mut s, b'2', &[]).await?,
            b'D' if !skip_until_sync => {
                if cur_sql.contains("obj_description(n.oid, 'pg_namespace')") {
                    send_row_desc_src(&mut s, &[("nsp", 0, 0, 25), ("cmt", 0, 0, 25), ("ok", 0, 0, 16)]).await?;
                } else if cur_sql.contains("pg_has_role") {
                    send_row_desc(&mut s, "bool").await?;
                } else if cur_sql.contains("EXPLAIN (VERBOSE, FORMAT JSON)") {
                    send_row_desc(&mut s, "QUERY PLAN").await?;
                } else if cur_sql.contains("over_lim") {
                    let cols = [
                        ("k", 0, 0, 25),
                        ("o", 0, 0, 23),
                        ("i", 0, 0, 20),
                        ("v", 0, 0, 16),
                        ("a", 0, 0, 25),
                        ("s", 0, 0, 25),
                        ("r", 0, 0, 25),
                        ("c", 0, 0, 25),
                    ];
                    send_row_desc_src(&mut s, &cols).await?;
                } else if cur_sql.contains("attrelid = req.rel") {
                    let cols = [
                        ("a", 0, 0, 20),
                        ("b", 0, 0, 23),
                        ("c", 0, 0, 25),
                        ("d", 0, 0, 25),
                        ("e", 0, 0, 25),
                        ("f", 0, 0, 25),
                        ("g", 0, 0, 25),
                        ("h", 0, 0, 25),
                        ("i", 0, 0, 16),
                        ("j", 0, 0, 25),
                        ("k", 0, 0, 25),
                        ("l", 0, 0, 16),
                    ];
                    send_row_desc_src(&mut s, &cols).await?;
                } else if describe_table_sql(&mut s, &cur_sql).await? {
                } else {
                    let cols: Vec<(&str, u32, i16, u32)> =
                        (0..cfg.col_count.max(1)).map(|_| (cfg.col_name.as_str(), cfg.col_source.0, cfg.col_source.1, 25)).collect();
                    send_row_desc_src(&mut s, &cols).await?;
                }
            }
            b'C' => {
                cfg.obs.lock().unwrap().closes += 1;
                write_frame(&mut s, b'3', &[]).await?;
            }
            b'E' if !skip_until_sync => {
                let nul = body.iter().position(|&b| b == 0).unwrap_or(body.len());
                let max = body.get(nul + 1..nul + 5).map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0) as usize;
                if cur_sql.contains("SET LOCAL jit = off") {
                    cfg.obs.lock().unwrap().jit_attempts += 1;
                    if cfg.jit_unsupported {
                        send_err_code(&mut s, "42704", "unrecognized configuration parameter").await?;
                        tx = b'E';
                        skip_until_sync = true;
                    } else {
                        write_frame(&mut s, b'C', b"SET\0").await?;
                    }
                } else if cur_sql == "SAVEPOINT fugue_cat" || cur_sql == "RELEASE SAVEPOINT fugue_cat" {
                    write_frame(&mut s, b'C', b"SAVEPOINT\0").await?;
                } else if cur_sql.contains("current_database()") {
                    if cfg.stall == StallAt::CurrentDb {
                        cfg.started.notify_waiters();
                        cfg.release.notified().await;
                    }
                    send_data_row(&mut s, &[Some("postgres".to_owned())]).await?;
                    write_frame(&mut s, b'C', b"SELECT 1\0").await?;
                } else if execute_table_sql(&mut s, &cur_sql, cfg.table_fixture.as_ref()).await? {
                } else if cur_sql.contains("obj_description(n.oid, 'pg_namespace')") {
                    if cfg.stall == StallAt::Catalog {
                        cfg.started.notify_waiters();
                        cfg.release.notified().await;
                    }
                    let cmt = cfg.schema_comment.clone().unwrap_or_else(|| "pw=postgres://u:s3cr3t@h/db".to_owned());
                    send_data_row(&mut s, &[Some("public".to_owned()), Some(cmt), Some("t".to_owned())]).await?;
                    write_frame(&mut s, b'C', b"SELECT 1\0").await?;
                } else if cur_sql.contains("pg_has_role") {
                    if cfg.stall == StallAt::Role {
                        cfg.started.notify_waiters();
                        cfg.release.notified().await;
                    }
                    let powerful = cfg.role_powerful_flag.as_ref().map_or(cfg.role_powerful, |f| f.load(Ordering::SeqCst));
                    let v = if powerful { "t" } else { "f" };
                    send_data_row(&mut s, &[Some(v.to_owned())]).await?;
                    write_frame(&mut s, b'C', b"SELECT 1\0").await?;
                } else if cur_sql.contains("EXPLAIN (VERBOSE, FORMAT JSON)") {
                    if cfg.stall == StallAt::Explain {
                        cfg.started.notify_waiters();
                        cfg.release.notified().await;
                    }
                    let plan = cfg.explain_json.as_deref().unwrap_or(r#"[{"Plan":{"Node Type":"Result"}}]"#);
                    send_data_row(&mut s, &[Some(plan.to_owned())]).await?;
                    write_frame(&mut s, b'C', b"EXPLAIN\0").await?;
                } else if cur_sql.contains("over_lim") {
                    for row in &cfg.plan_rels_rows {
                        send_data_row(&mut s, row).await?;
                    }
                    write_frame(&mut s, b'C', b"SELECT 1\0").await?;
                } else if cur_sql.contains("attrelid = req.rel") {
                    for row in &cfg.source_rows {
                        send_data_row(&mut s, row).await?;
                    }
                    write_frame(&mut s, b'C', format!("SELECT {}\0", cfg.source_rows.len()).as_bytes()).await?;
                } else {
                    if cfg.stall == StallAt::Stmt {
                        cfg.started.notify_waiters();
                        cfg.release.notified().await;
                    }
                    if let Some(ref n) = cfg.stmt_notice {
                        send_notice(&mut s, n).await?;
                    }
                    if let Some(ref e) = cfg.stmt_err {
                        send_err(&mut s, e).await?;
                    } else {
                        let limit = if max == 0 { cfg.rows.len() } else { max };
                        let mut sent = 0;
                        let mut errored = false;
                        while cursor < cfg.rows.len() && sent < limit {
                            if cfg.error_after_row == Some(cursor) {
                                send_err(&mut s, "boom on later row").await?;
                                errored = true;
                                break;
                            }
                            send_data_row(&mut s, &cfg.rows[cursor]).await?;
                            cursor += 1;
                            sent += 1;
                        }
                        if !errored {
                            if cursor < cfg.rows.len() {
                                write_frame(&mut s, b's', &[]).await?;
                            } else {
                                write_frame(&mut s, b'C', b"SELECT 1\0").await?;
                            }
                        }
                    }
                }
            }
            b'S' => {
                skip_until_sync = false;
                write_frame(&mut s, b'Z', &[tx]).await?;
            }
            _ => {}
        }
    }
    Ok(())
}

async fn start_fake(cfg: FakeCfg) -> FakeSrv {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let obs = Arc::clone(&cfg.obs);
    let cfg = Arc::new(cfg);
    let seq = Arc::new(AtomicUsize::new(1));
    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let pid = i32::try_from(seq.fetch_add(1, Ordering::SeqCst)).unwrap();
            let cfg = Arc::clone(&cfg);
            tokio::spawn(async move {
                let _ = handle_fake(stream, cfg, pid).await;
            });
        }
    });
    FakeSrv { addr, obs, task }
}

fn conn_draft(name: &str, port: u16, label: &str, sensitive: Vec<&str>) -> crate::Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = "app".to_owned();
    d.settings.env_label = label.to_owned();
    d.settings.sensitive_columns = sensitive.into_iter().map(str::to_owned).collect();
    d.scope_kind = Some(ScopeKind::Workspace);
    d.workspace_id = WS.to_owned();
    d.auth = Some(Auth::None);
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d
}

fn call_of<'a>(
    c: &'a crate::Connection,
    sql: &'a str,
    limits: AgentLimits,
    cancel: CancellationToken,
    mask: Option<AgentTextMask>,
) -> AgentCall<'a> {
    AgentCall { conn: c, workspace_id: WS, session_id: "sess-fake", sql, limits, mask, cancel }
}

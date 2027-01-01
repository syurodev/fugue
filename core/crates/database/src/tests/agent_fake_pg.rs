//! CI-runnable fake PostgreSQL v3 tests for FUG-731 part A review fixes:
//! - Item 3: stale connection record (uses lease's label and sensitive patterns)
//! - Item 6: acquire/role/BEGIN/stmt stalls cancelled by vault lock or session end; slot cap of 8
//! - Item 7: mask error before 1 KiB cut; withhold truncated >2 KiB errors and >1 KiB notices
//! - Items 9 & 10: row/byte cap sends CancelRequest, skips drain, keeps read rows on later error
//! - Item 12: single wide row shrinks to fit or explains why
//! - Item 16: redacted cell uses the masked column name
//! - Item 19: row cell-count mismatch is refused

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::draft;
use crate::agent::{AgentCall, AgentLimits, AgentTextMask};
use crate::{Auth, ScopeKind, SslChoice, SslMode};

#[path = "agent_fake_pg_cases.rs"]
mod cases;

const CANCEL_CODE: u32 = 80877102;
const WS: &str = "ws-agent-fake";

#[derive(Clone, Copy, PartialEq, Eq)]
enum StallAt {
    None,
    Role,
    Begin,
    Stmt,
}

#[derive(Default)]
struct Obs {
    cancels: usize,
    closes: usize,
    simple_queries: Vec<String>,
}

struct FakeCfg {
    stall: StallAt,
    role_powerful: bool,
    stmt_err: Option<String>,
    stmt_notice: Option<String>,
    col_name: String,
    col_count: usize,
    col_source: (u32, i16),
    explain_json: Option<String>,
    plan_rels_rows: Vec<Vec<Option<String>>>,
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
            role_powerful: false,
            stmt_err: None,
            stmt_notice: None,
            col_name: "secret_col".to_owned(),
            col_count: 1,
            col_source: (0, 0),
            explain_json: None,
            plan_rels_rows: Vec::new(),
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

async fn write_frame(s: &mut TcpStream, tag: u8, body: &[u8]) -> std::io::Result<()> {
    let len = i32::try_from(body.len() + 4).unwrap();
    s.write_u8(tag).await?;
    s.write_all(&len.to_be_bytes()).await?;
    s.write_all(body).await?;
    s.flush().await
}

async fn send_param(s: &mut TcpStream, k: &str, v: &str) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.extend_from_slice(k.as_bytes());
    b.push(0);
    b.extend_from_slice(v.as_bytes());
    b.push(0);
    write_frame(s, b'S', &b).await
}

async fn send_row_desc_src(s: &mut TcpStream, cols: &[(&str, u32, i16, u32)]) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.extend_from_slice(&i16::try_from(cols.len()).unwrap().to_be_bytes());
    for &(name, table_oid, attr_num, type_oid) in cols {
        b.extend_from_slice(name.as_bytes());
        b.push(0);
        b.extend_from_slice(&table_oid.to_be_bytes());
        b.extend_from_slice(&attr_num.to_be_bytes());
        b.extend_from_slice(&type_oid.to_be_bytes());
        b.extend_from_slice(&(-1i16).to_be_bytes());
        b.extend_from_slice(&(-1i32).to_be_bytes());
        b.extend_from_slice(&0i16.to_be_bytes());
    }
    write_frame(s, b'T', &b).await
}

async fn send_row_desc(s: &mut TcpStream, name: &str) -> std::io::Result<()> {
    send_row_desc_src(s, &[(name, 0, 0, 25)]).await
}

async fn send_data_row(s: &mut TcpStream, cells: &[Option<String>]) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.extend_from_slice(&i16::try_from(cells.len()).unwrap().to_be_bytes());
    for c in cells {
        match c {
            None => b.extend_from_slice(&(-1i32).to_be_bytes()),
            Some(text) => {
                b.extend_from_slice(&i32::try_from(text.len()).unwrap().to_be_bytes());
                b.extend_from_slice(text.as_bytes());
            }
        }
    }
    write_frame(s, b'D', &b).await
}

async fn send_err(s: &mut TcpStream, msg: &str) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.push(b'S');
    b.extend_from_slice(b"ERROR\0");
    b.push(b'C');
    b.extend_from_slice(b"XX000\0");
    b.push(b'M');
    b.extend_from_slice(msg.as_bytes());
    b.push(0);
    b.push(0);
    write_frame(s, b'E', &b).await
}

async fn send_notice(s: &mut TcpStream, msg: &str) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.push(b'S');
    b.extend_from_slice(b"NOTICE\0");
    b.push(b'M');
    b.extend_from_slice(msg.as_bytes());
    b.push(0);
    b.push(0);
    write_frame(s, b'N', &b).await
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
    write_frame(&mut s, b'R', &0i32.to_be_bytes()).await?;
    send_param(&mut s, "client_encoding", "UTF8").await?;
    send_param(&mut s, "standard_conforming_strings", "on").await?;
    let mut bkd = [0u8; 8];
    bkd[..4].copy_from_slice(&pid.to_be_bytes());
    bkd[4..].copy_from_slice(&(pid + 7).to_be_bytes());
    write_frame(&mut s, b'K', &bkd).await?;
    write_frame(&mut s, b'Z', b"I").await?;

    let mut cur_sql = String::new();
    let mut cursor = 0usize;
    let mut tx = b'I';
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
                if q.contains("statement_timeout") && cfg.stall == StallAt::Begin {
                    cfg.started.notify_waiters();
                    cfg.release.notified().await;
                }
                if q.starts_with("BEGIN") {
                    tx = b'T';
                } else if q.starts_with("ROLLBACK") || q.starts_with("COMMIT") {
                    tx = b'I';
                }
                write_frame(&mut s, b'C', b"BEGIN\0").await?;
                write_frame(&mut s, b'Z', &[tx]).await?;
            }
            b'P' => {
                let first = body.iter().position(|&b| b == 0).unwrap_or(0);
                let after = &body[first + 1..];
                let q_end = after.iter().position(|&b| b == 0).unwrap_or(after.len());
                cur_sql = String::from_utf8_lossy(&after[..q_end]).into_owned();
                cursor = 0;
                write_frame(&mut s, b'1', &[]).await?;
            }
            b'B' => write_frame(&mut s, b'2', &[]).await?,
            b'D' => {
                if cur_sql.contains("pg_has_role") {
                    send_row_desc(&mut s, "bool").await?;
                } else if cur_sql.contains("EXPLAIN (VERBOSE, FORMAT JSON)") {
                    send_row_desc(&mut s, "QUERY PLAN").await?;
                } else if cur_sql.contains("over_lim") {
                    send_row_desc_src(
                        &mut s,
                        &[
                            ("k", 0, 0, 25),
                            ("o", 0, 0, 23),
                            ("i", 0, 0, 20),
                            ("v", 0, 0, 16),
                            ("a", 0, 0, 25),
                            ("s", 0, 0, 25),
                            ("r", 0, 0, 25),
                            ("c", 0, 0, 25),
                        ],
                    )
                    .await?;
                } else if cur_sql.contains("attrelid = req.rel") {
                    send_row_desc_src(
                        &mut s,
                        &[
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
                        ],
                    )
                    .await?;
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
            b'E' => {
                let nul = body.iter().position(|&b| b == 0).unwrap_or(body.len());
                let max = body.get(nul + 1..nul + 5).map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0) as usize;
                if cur_sql.contains("pg_has_role") {
                    if cfg.stall == StallAt::Role {
                        cfg.started.notify_waiters();
                        cfg.release.notified().await;
                    }
                    let v = if cfg.role_powerful { "t" } else { "f" };
                    send_data_row(&mut s, &[Some(v.to_owned())]).await?;
                    write_frame(&mut s, b'C', b"SELECT 1\0").await?;
                } else if cur_sql.contains("EXPLAIN (VERBOSE, FORMAT JSON)") {
                    let plan = cfg.explain_json.as_deref().unwrap_or(r#"[{"Plan":{"Node Type":"Result"}}]"#);
                    send_data_row(&mut s, &[Some(plan.to_owned())]).await?;
                    write_frame(&mut s, b'C', b"EXPLAIN\0").await?;
                } else if cur_sql.contains("over_lim") {
                    for row in &cfg.plan_rels_rows {
                        send_data_row(&mut s, row).await?;
                    }
                    write_frame(&mut s, b'C', b"SELECT 1\0").await?;
                } else if cur_sql.contains("attrelid = req.rel") {
                    write_frame(&mut s, b'C', b"SELECT 0\0").await?;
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
            b'S' => write_frame(&mut s, b'Z', &[tx]).await?,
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
    conn: &'a crate::Connection,
    sql: &'a str,
    limits: AgentLimits,
    cancel: CancellationToken,
    mask: Option<AgentTextMask>,
) -> AgentCall<'a> {
    AgentCall { conn, workspace_id: WS, sql, limits, mask, cancel }
}

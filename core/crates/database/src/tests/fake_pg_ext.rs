//! Fake PostgreSQL v3 extended-protocol server for query session tests (Rules 1–11).

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustls::ServerConfig;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

use super::fake_pg_ext_actions::{read_msg, run_action, send_param, write_frame};
pub(crate) use super::fake_pg_ext_portal::ExtAction;
use super::fake_pg_ext_portal::{
    describe_action, exec_portal_batch, handle_tx_command, parse_bind_message, DescribeOut, ExtFaults, PortalState,
};

pub(crate) const CANCEL_CODE: u32 = 80877102;
pub(crate) const SSL_CODE: u32 = 80877103;

#[derive(Clone)]
pub(crate) enum ExtSsl {
    Plain,
    Accept { config: Arc<ServerConfig> },
}

#[derive(Clone)]
pub(crate) struct ExtCol {
    pub(crate) name: String,
    pub(crate) oid: u32,
}

#[derive(Default)]
pub(crate) struct ExtObserved {
    pub(crate) saw_simple_query: bool,
    pub(crate) queries: Vec<String>,
    pub(crate) parsed: Vec<String>,
    pub(crate) result_formats: Vec<Vec<i16>>,
    pub(crate) bind_param_formats: Vec<Vec<i16>>,
    pub(crate) bind_params: Vec<Vec<Option<Vec<u8>>>>,
    pub(crate) cancels: Vec<(i32, i32)>,
    pub(crate) cancel_was_tls: Vec<bool>,
    pub(crate) saw_copy_fail: bool,
    pub(crate) saw_terminate: bool,
    pub(crate) terminated_conns: Vec<usize>,
    pub(crate) execute_limits: Vec<i32>,
    pub(crate) close_count: usize,
    pub(crate) sync_count: usize,
    pub(crate) tx_statuses_at_sync: Vec<u8>,
    pub(crate) saw_portal_suspended: bool,
}

type Handler = Arc<dyn Fn(&str) -> ExtAction + Send + Sync>;

pub(crate) struct ExtConfig {
    pub(crate) ssl: ExtSsl,
    pub(crate) md5_auth: Option<(String, String)>,
    pub(crate) client_encoding: String,
    pub(crate) standard_conforming_strings: String,
    pub(crate) cancel_hold: Duration,
    pub(crate) handler: Handler,
    pub(crate) query_started: Option<Arc<Notify>>,
    pub(crate) cancel_seen: Option<Arc<Notify>>,
    pub(crate) cancel_closed: Option<Arc<AtomicBool>>,
    pub(crate) terminate_seen: Option<Arc<Notify>>,
    pub(crate) hang_after_n_conns: Option<usize>,
    pub(crate) startup_seen: Option<Arc<Notify>>,
    pub(crate) release_startup: Option<Arc<Notify>>,
    pub(crate) batch_pause_at: Option<(usize, Arc<Notify>, Arc<Notify>)>,
    pub(crate) faults: ExtFaults,
}

pub(crate) struct FakePgExt {
    pub(crate) addr: SocketAddr,
    pub(crate) obs: Arc<Mutex<ExtObserved>>,
    pub(crate) connects: Arc<AtomicUsize>,
    task: JoinHandle<()>,
}

impl Drop for FakePgExt {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakePgExt {
    pub(crate) async fn start(cfg: ExtConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let obs = Arc::new(Mutex::new(ExtObserved::default()));
        let connects = Arc::new(AtomicUsize::new(0));
        let cancel_notify = Arc::new(Notify::new());
        let cfg = Arc::new(cfg);
        let (o, c_cnt, cn) = (Arc::clone(&obs), Arc::clone(&connects), Arc::clone(&cancel_notify));
        let pid_seq = Arc::new(AtomicUsize::new(100));
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let conn_idx = c_cnt.fetch_add(1, Ordering::SeqCst) + 1;
                let pid = i32::try_from(pid_seq.fetch_add(1, Ordering::SeqCst)).unwrap();
                let (cfg, o, cn) = (Arc::clone(&cfg), Arc::clone(&o), Arc::clone(&cn));
                tokio::spawn(async move {
                    let _ = handle_conn(stream, cfg, o, cn, pid, conn_idx).await;
                });
            }
        });
        Self { addr, obs, connects, task }
    }

    pub(crate) fn queries(&self) -> Vec<String> {
        self.obs.lock().unwrap().queries.clone()
    }

    pub(crate) fn cancels(&self) -> Vec<(i32, i32)> {
        self.obs.lock().unwrap().cancels.clone()
    }
}

async fn handle_conn(
    mut tcp: TcpStream,
    cfg: Arc<ExtConfig>,
    obs: Arc<Mutex<ExtObserved>>,
    cn: Arc<Notify>,
    pid: i32,
    conn_idx: usize,
) -> std::io::Result<()> {
    let mut hdr = [0u8; 8];
    tcp.read_exact(&mut hdr).await?;
    let mut len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
    let mut code = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);

    if code == SSL_CODE {
        match &cfg.ssl {
            ExtSsl::Plain => {
                tcp.write_all(b"N").await?;
                tcp.flush().await?;
                tcp.read_exact(&mut hdr).await?;
                len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
                code = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
            }
            ExtSsl::Accept { config } => {
                tcp.write_all(b"S").await?;
                tcp.flush().await?;
                let mut tls = TlsAcceptor::from(Arc::clone(config)).accept(tcp).await?;
                tls.read_exact(&mut hdr).await?;
                len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
                code = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
                return handle_startup_and_loop(&mut tls, len, code, true, cfg, obs, cn, pid, conn_idx).await;
            }
        }
    }
    handle_startup_and_loop(&mut tcp, len, code, false, cfg, obs, cn, pid, conn_idx).await
}

#[allow(clippy::too_many_arguments)]
async fn handle_startup_and_loop<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    len: usize,
    code: u32,
    used_tls: bool,
    cfg: Arc<ExtConfig>,
    obs: Arc<Mutex<ExtObserved>>,
    cn: Arc<Notify>,
    pid: i32,
    conn_idx: usize,
) -> std::io::Result<()> {
    if code == CANCEL_CODE {
        let mut rest = [0u8; 8];
        s.read_exact(&mut rest).await?;
        let c_pid = i32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]);
        let c_key = i32::from_be_bytes([rest[4], rest[5], rest[6], rest[7]]);
        {
            let mut g = obs.lock().unwrap();
            g.cancels.push((c_pid, c_key));
            g.cancel_was_tls.push(used_tls);
        }
        if let Some(n) = &cfg.cancel_seen {
            n.notify_waiters();
        }
        cn.notify_waiters();
        if !cfg.cancel_hold.is_zero() {
            tokio::time::sleep(cfg.cancel_hold).await;
        }
        if let Some(closed) = &cfg.cancel_closed {
            closed.store(true, Ordering::SeqCst);
        }
        return Ok(());
    }
    if len > 8 {
        let mut rest = vec![0u8; len - 8];
        s.read_exact(&mut rest).await?;
    }
    if cfg.hang_after_n_conns.is_some_and(|n| conn_idx > n) {
        if let Some(seen) = &cfg.startup_seen {
            seen.notify_waiters();
        }
        if let Some(rel) = &cfg.release_startup {
            rel.notified().await;
        }
    }
    let key = pid * 17 + 42;
    if let Some((user, pw)) = &cfg.md5_auth {
        let salt = [0x11u8, 0x22, 0x33, 0x44];
        let mut body = 5i32.to_be_bytes().to_vec();
        body.extend_from_slice(&salt);
        write_frame(s, b'R', &body).await?;
        let (tag, pw_body) = read_msg(s).await?;
        if tag != b'p' {
            return Ok(());
        }
        let got = String::from_utf8_lossy(pw_body.split(|&b| b == 0).next().unwrap_or(&[]));
        let want = postgres_protocol::authentication::md5_hash(user.as_bytes(), pw.as_bytes(), salt);
        if got != want {
            return Ok(());
        }
    }
    write_frame(s, b'R', &0i32.to_be_bytes()).await?;
    send_param(s, "client_encoding", &cfg.client_encoding).await?;
    send_param(s, "standard_conforming_strings", &cfg.standard_conforming_strings).await?;
    let mut bkd = [0u8; 8];
    bkd[..4].copy_from_slice(&pid.to_be_bytes());
    bkd[4..].copy_from_slice(&key.to_be_bytes());
    write_frame(s, b'K', &bkd).await?;
    write_frame(s, b'Z', b"I").await?;

    let mut cur_sql = String::new();
    let mut tx_status = b'I';
    let mut portal: Option<PortalState> = None;
    let mut pending_action: Option<ExtAction> = None;
    let mut pending_nodata = false;
    let mut saw_close_before_sync = false;
    let mut exec_seq = 0usize;
    while let Ok((tag, body)) = read_msg(s).await {
        match tag {
            b'X' => {
                let mut g = obs.lock().unwrap();
                g.saw_terminate = true;
                g.terminated_conns.push(conn_idx);
                drop(g);
                if let Some(n) = &cfg.terminate_seen {
                    n.notify_waiters();
                }
                break;
            }
            b'Q' => {
                if cfg.faults.allow_catalog_tx {
                    let sql = String::from_utf8_lossy(&body).trim_end_matches('\0').trim().to_owned();
                    tx_status = if sql.starts_with("BEGIN") {
                        b'T'
                    } else if sql.starts_with("COMMIT") || sql.starts_with("ROLLBACK") {
                        b'I'
                    } else {
                        tx_status
                    };
                    write_frame(s, b'C', b"OK\0").await?;
                    write_frame(s, b'Z', &[tx_status]).await?;
                } else {
                    obs.lock().unwrap().saw_simple_query = true;
                    break;
                }
            }
            b'P' => {
                let first_nul = body.iter().position(|&b| b == 0).unwrap_or(0);
                let after = &body[first_nul + 1..];
                let q_nul = after.iter().position(|&b| b == 0).unwrap_or(after.len());
                cur_sql = String::from_utf8_lossy(&after[..q_nul]).into_owned();
                obs.lock().unwrap().parsed.push(cur_sql.clone());
                portal = None;
                pending_action = None;
                pending_nodata = false;
                write_frame(s, b'1', &[]).await?;
            }
            b'B' => {
                let mut rest = &body[..];
                for _ in 0..2 {
                    let n = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
                    rest = rest.get(n + 1..).unwrap_or(&[]);
                }
                let (pfmt, params, rfmt) = parse_bind_message(rest);
                {
                    let mut g = obs.lock().unwrap();
                    g.bind_param_formats.push(pfmt);
                    g.bind_params.push(params);
                    g.result_formats.push(rfmt);
                }
                portal = None;
                pending_action = None;
                pending_nodata = false;
                write_frame(s, b'2', &[]).await?;
            }
            b'D' => {
                let action = (cfg.handler)(&cur_sql);
                match describe_action(s, action).await? {
                    DescribeOut::Portal(p) => {
                        portal = Some(p);
                        pending_action = None;
                        pending_nodata = false;
                    }
                    DescribeOut::Deferred(a) => {
                        pending_action = Some(a);
                        pending_nodata = true;
                    }
                }
            }
            b'H' => {}
            b'f' => obs.lock().unwrap().saw_copy_fail = true,
            b'C' => {
                obs.lock().unwrap().close_count += 1;
                if cfg.faults.hang_on_close {
                    std::future::pending::<()>().await;
                }
                let first_close = obs.lock().unwrap().close_count == 1;
                if let Some((seen, rel)) = cfg.faults.pause_on_close.as_ref().filter(|_| first_close) {
                    let w = rel.notified();
                    tokio::pin!(w);
                    w.as_mut().enable();
                    seen.notify_waiters();
                    w.await;
                }
                saw_close_before_sync = true;
                portal = None;
                pending_action = None;
                pending_nodata = false;
                write_frame(s, b'3', &[]).await?;
            }
            b'E' => {
                exec_seq += 1;
                if let Some((at, seen, rel)) = &cfg.faults.pause_before_execute {
                    if exec_seq == *at {
                        let w = rel.notified();
                        tokio::pin!(w);
                        w.as_mut().enable();
                        seen.notify_waiters();
                        w.await;
                    }
                }
                let n = body.iter().position(|&b| b == 0).unwrap_or(body.len());
                let max_rows = body.get(n + 1..n + 5).map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0);
                obs.lock().unwrap().execute_limits.push(max_rows);
                if let Some(p) = portal.as_mut() {
                    if p.cursor == 0 {
                        obs.lock().unwrap().queries.push(cur_sql.clone());
                        if let Some(notify) = &cfg.query_started {
                            notify.notify_waiters();
                        }
                    } else if p.wait_cancel_at_row.is_some() {
                        if let Some(notify) = &cfg.query_started {
                            notify.notify_waiters();
                        }
                    }
                    let done =
                        exec_portal_batch(s, p, max_rows, &obs, &cn, &mut tx_status, cfg.batch_pause_at.as_ref(), &cfg.faults).await?;
                    if done {
                        portal = None;
                    }
                } else {
                    let sql = cur_sql.clone();
                    obs.lock().unwrap().queries.push(sql.clone());
                    if let Some(notify) = &cfg.query_started {
                        notify.notify_waiters();
                    }
                    let action = pending_action.take().unwrap_or_else(|| (cfg.handler)(&sql));
                    let skip_nodata = std::mem::take(&mut pending_nodata);
                    if !handle_tx_command(s, &sql, &action, &mut tx_status).await? {
                        run_action(s, action, &obs, &cn, &mut tx_status, skip_nodata).await?;
                    }
                }
            }
            b'S' => {
                if saw_close_before_sync {
                    saw_close_before_sync = false;
                    if let Some((ref st, ref msg)) = cfg.faults.close_error {
                        super::fake_pg_ext_actions::send_error(s, st, msg, 0).await?;
                    }
                }
                {
                    let mut g = obs.lock().unwrap();
                    g.sync_count += 1;
                    g.tx_statuses_at_sync.push(tx_status);
                }
                portal = None;
                pending_action = None;
                pending_nodata = false;
                write_frame(s, b'Z', &[tx_status]).await?;
            }
            _ => {}
        }
    }
    Ok(())
}

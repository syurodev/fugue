//! In-process fake PostgreSQL v3 server for hostile protocol, auth and TLS tests.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use postgres_protocol::authentication;
use rustls::ServerConfig;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

use super::fake_pg_scram::do_scram;

#[derive(Clone)]
pub(crate) enum SslBehavior {
    /// Do not expect SSLRequest; go straight to StartupMessage.
    Plain,
    /// Answer `b'N'` to SSLRequest (refuse TLS).
    Refuse,
    /// Answer `b'S'` followed immediately by extra injected bytes before TLS handshake.
    TrailingAfterAccept(&'static [u8]),
    /// Answer `b'S'` and complete the TLS handshake with the given config & leaf DER.
    Accept { config: Arc<ServerConfig>, leaf_der: Vec<u8> },
}

#[derive(Clone)]
pub(crate) enum AuthBehavior {
    AuthOkOnly,
    ReadyWithoutAuthOk,
    Cleartext,
    Gss,
    Sspi,
    Unknown(i32),
    Md5 { user: String, password: String },
    Scram { password: String, offer_plus: bool, bad_server_sig: bool },
    Error { sqlstate: String, message: String },
}

#[derive(Clone)]
pub(crate) struct FakePgConfig {
    pub(crate) ssl: SslBehavior,
    pub(crate) auth: AuthBehavior,
    pub(crate) server_version: String,
    pub(crate) oversized_after_auth: bool,
    pub(crate) hang_before_auth: bool,
    pub(crate) databases: Vec<Vec<u8>>,
    pub(crate) drop_on_first_query: bool,
    pub(crate) query_delay: Option<Duration>,
    pub(crate) raw_query_err: Option<(String, String)>,
}

impl Default for FakePgConfig {
    fn default() -> Self {
        Self {
            ssl: SslBehavior::Plain,
            auth: AuthBehavior::AuthOkOnly,
            server_version: "17.2 (fake)".to_owned(),
            oversized_after_auth: false,
            hang_before_auth: false,
            databases: vec![b"postgres".to_vec()],
            drop_on_first_query: false,
            query_delay: None,
            raw_query_err: None,
        }
    }
}

#[derive(Default, Debug)]
pub(crate) struct Observed {
    pub(crate) ssl_requested: bool,
    pub(crate) startup_params: Vec<(String, String)>,
    pub(crate) got_password_message: bool,
    pub(crate) got_post_ssl_bytes: bool,
    pub(crate) chosen_sasl_mech: Option<String>,
    pub(crate) queries: Vec<String>,
}

pub(crate) struct FakePg {
    pub(crate) addr: SocketAddr,
    pub(crate) observed: Arc<Mutex<Observed>>,
    pub(crate) connects: Arc<AtomicUsize>,
    pub(crate) max_active_queries: Arc<AtomicUsize>,
    pub(crate) drop_armed: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

impl Drop for FakePg {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakePg {
    pub(crate) async fn start(cfg: FakePgConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let observed = Arc::new(Mutex::new(Observed::default()));
        let connects = Arc::new(AtomicUsize::new(0));
        let active_queries = Arc::new(AtomicUsize::new(0));
        let max_active_queries = Arc::new(AtomicUsize::new(0));
        let drop_armed = Arc::new(AtomicBool::new(cfg.drop_on_first_query));
        let (obs, c_cnt, act, max_act, armed) = (
            Arc::clone(&observed),
            Arc::clone(&connects),
            Arc::clone(&active_queries),
            Arc::clone(&max_active_queries),
            Arc::clone(&drop_armed),
        );
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                c_cnt.fetch_add(1, Ordering::SeqCst);
                let (cfg, obs, act, max_act, armed) =
                    (cfg.clone(), Arc::clone(&obs), Arc::clone(&act), Arc::clone(&max_act), Arc::clone(&armed));
                tokio::spawn(async move {
                    let _ = handle_conn(stream, cfg, obs, act, max_act, armed).await;
                });
            }
        });
        Self { addr, observed, connects, max_active_queries, drop_armed, task }
    }

    pub(crate) fn observed(&self) -> Observed {
        let g = self.observed.lock().unwrap();
        Observed {
            ssl_requested: g.ssl_requested,
            startup_params: g.startup_params.clone(),
            got_password_message: g.got_password_message,
            got_post_ssl_bytes: g.got_post_ssl_bytes,
            chosen_sasl_mech: g.chosen_sasl_mech.clone(),
            queries: g.queries.clone(),
        }
    }
}

pub(super) async fn write_frame<S: AsyncWrite + Unpin>(s: &mut S, tag: u8, body: &[u8]) -> std::io::Result<()> {
    let len = u32::try_from(body.len() + 4).unwrap();
    let mut header = [0u8; 5];
    header[0] = tag;
    header[1..].copy_from_slice(&len.to_be_bytes());
    s.write_all(&header).await?;
    s.write_all(body).await?;
    s.flush().await
}

async fn read_startup<S: AsyncRead + Unpin>(s: &mut S) -> std::io::Result<(i32, Vec<(String, String)>)> {
    let mut hdr = [0u8; 8];
    s.read_exact(&mut hdr).await?;
    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
    let code = i32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    if len <= 8 {
        return Ok((code, Vec::new()));
    }
    let mut body = vec![0u8; len - 8];
    s.read_exact(&mut body).await?;
    let parts: Vec<&[u8]> = body.split(|&b| b == 0).filter(|p| !p.is_empty()).collect();
    let mut params = Vec::new();
    for pair in parts.chunks(2) {
        if pair.len() == 2 {
            params.push((String::from_utf8_lossy(pair[0]).into_owned(), String::from_utf8_lossy(pair[1]).into_owned()));
        }
    }
    Ok((code, params))
}

async fn handle_conn(
    mut stream: TcpStream,
    cfg: FakePgConfig,
    obs: Arc<Mutex<Observed>>,
    active: Arc<AtomicUsize>,
    max_active: Arc<AtomicUsize>,
    drop_armed: Arc<AtomicBool>,
) -> std::io::Result<()> {
    let (code, first_params) = read_startup(&mut stream).await?;
    if code == 80_877_103 {
        obs.lock().unwrap().ssl_requested = true;
        match &cfg.ssl {
            SslBehavior::Refuse => {
                stream.write_all(b"N").await?;
                stream.flush().await?;
                return Ok(());
            }
            SslBehavior::TrailingAfterAccept(extra) => {
                stream.write_all(b"S").await?;
                stream.write_all(extra).await?;
                stream.flush().await?;
                let mut probe = [0u8; 1];
                if let Ok(Ok(n)) = tokio::time::timeout(std::time::Duration::from_millis(150), stream.read(&mut probe)).await {
                    if n > 0 {
                        obs.lock().unwrap().got_post_ssl_bytes = true;
                    }
                }
                return Ok(());
            }
            SslBehavior::Accept { config, leaf_der } => {
                stream.write_all(b"S").await?;
                stream.flush().await?;
                let acceptor = TlsAcceptor::from(Arc::clone(config));
                let mut tls = acceptor.accept(stream).await?;
                let (_, params) = read_startup(&mut tls).await?;
                return run_session(&mut tls, params, &cfg, &obs, Some(leaf_der), &active, &max_active, &drop_armed).await;
            }
            SslBehavior::Plain => return Ok(()),
        }
    }
    run_session(&mut stream, first_params, &cfg, &obs, None, &active, &max_active, &drop_armed).await
}

pub(super) async fn send_error<S: AsyncWrite + Unpin>(s: &mut S, sqlstate: &str, message: &str) -> std::io::Result<()> {
    let mut body = Vec::new();
    body.push(b'S');
    body.extend_from_slice(b"FATAL\0");
    body.push(b'C');
    body.extend_from_slice(sqlstate.as_bytes());
    body.push(0);
    body.push(b'M');
    body.extend_from_slice(message.as_bytes());
    body.push(0);
    body.push(0);
    write_frame(s, b'E', &body).await
}

async fn send_ready<S: AsyncWrite + Unpin>(s: &mut S) -> std::io::Result<()> {
    write_frame(s, b'Z', b"I").await
}

pub(super) async fn read_frontend_msg<S: AsyncRead + Unpin>(s: &mut S) -> std::io::Result<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 5];
    s.read_exact(&mut hdr).await?;
    let len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
    let mut body = vec![0u8; len.saturating_sub(4)];
    if !body.is_empty() {
        s.read_exact(&mut body).await?;
    }
    Ok((hdr[0], body))
}

#[allow(clippy::too_many_arguments)]
async fn run_session<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    params: Vec<(String, String)>,
    cfg: &FakePgConfig,
    obs: &Arc<Mutex<Observed>>,
    leaf_der: Option<&[u8]>,
    active: &AtomicUsize,
    max_active: &AtomicUsize,
    drop_armed: &AtomicBool,
) -> std::io::Result<()> {
    obs.lock().unwrap().startup_params = params;
    if cfg.hang_before_auth {
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        return Ok(());
    }
    match &cfg.auth {
        AuthBehavior::AuthOkOnly => {
            write_frame(s, b'R', &0i32.to_be_bytes()).await?;
        }
        AuthBehavior::ReadyWithoutAuthOk => {
            // Send ReadyForQuery directly without AuthenticationOk.
        }
        AuthBehavior::Cleartext => {
            write_frame(s, b'R', &3i32.to_be_bytes()).await?;
            if let Ok((b'p', _)) = read_frontend_msg(s).await {
                obs.lock().unwrap().got_password_message = true;
            }
            return Ok(());
        }
        AuthBehavior::Gss => {
            write_frame(s, b'R', &7i32.to_be_bytes()).await?;
            if let Ok((b'p', _)) = read_frontend_msg(s).await {
                obs.lock().unwrap().got_password_message = true;
            }
            return Ok(());
        }
        AuthBehavior::Sspi => {
            write_frame(s, b'R', &9i32.to_be_bytes()).await?;
            if let Ok((b'p', _)) = read_frontend_msg(s).await {
                obs.lock().unwrap().got_password_message = true;
            }
            return Ok(());
        }
        AuthBehavior::Unknown(kind) => {
            write_frame(s, b'R', &kind.to_be_bytes()).await?;
            if let Ok((b'p', _)) = read_frontend_msg(s).await {
                obs.lock().unwrap().got_password_message = true;
            }
            return Ok(());
        }
        AuthBehavior::Error { sqlstate, message } => {
            send_error(s, sqlstate, message).await?;
            return Ok(());
        }
        AuthBehavior::Md5 { user, password } => {
            let salt = [0x11, 0x22, 0x33, 0x44];
            let mut body = 5i32.to_be_bytes().to_vec();
            body.extend_from_slice(&salt);
            write_frame(s, b'R', &body).await?;
            let (tag, pw_body) = read_frontend_msg(s).await?;
            if tag != b'p' {
                return Ok(());
            }
            obs.lock().unwrap().got_password_message = true;
            let got = String::from_utf8_lossy(pw_body.split(|&b| b == 0).next().unwrap_or(&[]));
            let want = authentication::md5_hash(user.as_bytes(), password.as_bytes(), salt);
            if got != want {
                send_error(s, "28P01", "password authentication failed").await?;
                return Ok(());
            }
            write_frame(s, b'R', &0i32.to_be_bytes()).await?;
        }
        AuthBehavior::Scram { password, offer_plus, bad_server_sig } => {
            if !do_scram(s, password, *offer_plus, *bad_server_sig, leaf_der, obs).await? {
                return Ok(());
            }
            write_frame(s, b'R', &0i32.to_be_bytes()).await?;
        }
    }
    if cfg.oversized_after_auth {
        let len: u32 = 2 * 1024 * 1024;
        let mut hdr = [0u8; 5];
        hdr[0] = b'S';
        hdr[1..].copy_from_slice(&len.to_be_bytes());
        s.write_all(&hdr).await?;
        s.flush().await?;
        return Ok(());
    }
    send_ready(s).await?;
    while let Ok((tag, body)) = read_frontend_msg(s).await {
        if tag == b'X' {
            break;
        }
        if tag == b'Q' {
            let sql = String::from_utf8_lossy(body.split(|&b| b == 0).next().unwrap_or(&[])).into_owned();
            obs.lock().unwrap().queries.push(sql.clone());
            if drop_armed.swap(false, Ordering::SeqCst) {
                return Ok(());
            }
            let cur = active.fetch_add(1, Ordering::SeqCst) + 1;
            max_active.fetch_max(cur, Ordering::SeqCst);
            if let Some(delay) = cfg.query_delay {
                tokio::time::sleep(delay).await;
            }
            if let Some((sqlstate, msg)) = &cfg.raw_query_err {
                send_error(s, sqlstate, msg).await?;
                send_ready(s).await?;
            } else if sql.contains("pg_database") {
                for db in &cfg.databases {
                    send_bytes_row(s, db).await?;
                }
                write_frame(s, b'C', b"SELECT\0").await?;
                send_ready(s).await?;
            } else {
                let val = if sql.eq_ignore_ascii_case("SELECT 1") { "1" } else { &cfg.server_version };
                send_bytes_row(s, val.as_bytes()).await?;
                write_frame(s, b'C', b"SELECT 1\0").await?;
                send_ready(s).await?;
            }
            active.fetch_sub(1, Ordering::SeqCst);
        }
    }
    Ok(())
}

async fn send_bytes_row<S: AsyncWrite + Unpin>(s: &mut S, value: &[u8]) -> std::io::Result<()> {
    let mut row = Vec::with_capacity(6 + value.len());
    row.extend_from_slice(&1i16.to_be_bytes());
    let len = i32::try_from(value.len()).unwrap();
    row.extend_from_slice(&len.to_be_bytes());
    row.extend_from_slice(value);
    write_frame(s, b'D', &row).await
}

//! In-process fake MySQL/MariaDB server for testing security rules and error handling.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use mysql_common::constants::{CapabilityFlags, UTF8MB4_GENERAL_CI};
use rcgen::{CertificateParams, KeyPair};
use rustls::pki_types::PrivatePkcs8KeyDer;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

use super::fake_mysql_auth::{handle_auth, handle_queries};
use super::fake_mysql_rsa::TestRsaKey;

pub(crate) const DEFAULT_NONCE: &[u8; 20] = b"12345678901234567890";

#[derive(Clone)]
pub(crate) enum MyAuth {
    NativeOk,
    CachingSha2Fast,
    CachingSha2Full { send_rsa_key: bool },
    CachingSha2FullRsa(Arc<TestRsaKey>),
    Sha256 { send_rsa_key: bool },
    Sha256Rsa(Arc<TestRsaKey>),
    Sha256Tls,
    HostileRsaPem(Vec<u8>),
    Ed25519,
    Ed25519BadNonceSwitch,
    HostilePlugin(&'static str),
    DoubleSwitch,
    OldAuthSwitch,
    SwitchAfterMoreData,
    OutOfOrderMoreData,
    RepeatedFullAuth,
    MoreDataAfterFastAuth,
    ErrOnAuth { errno: u16, msg: String },
    StallOnAuth,
}

#[derive(Clone)]
pub(crate) enum MyQuery {
    Normal { version: String },
    LongDeprecateEof { version: String },
    List { databases: Vec<Vec<u8>> },
    DropBeforeReplyOnce { databases: Vec<Vec<u8>> },
    LocalInfile,
    Err { errno: u16, msg: String },
    Oversized,
    SplitPacket,
    BadSeq,
}

#[derive(Clone)]
pub(crate) enum MyGreeting {
    Normal,
    Err1130(String),
    NoSsl,
    Stall,
    Oversized,
    SplitPacket,
}

#[derive(Clone)]
pub(crate) struct FakeMyConfig {
    pub(crate) greeting: MyGreeting,
    pub(crate) plugin: String,
    pub(crate) tls: bool,
    pub(crate) deprecate_eof: bool,
    pub(crate) auth: MyAuth,
    pub(crate) query: MyQuery,
}

impl Default for FakeMyConfig {
    fn default() -> Self {
        Self {
            greeting: MyGreeting::Normal,
            plugin: "mysql_native_password".to_owned(),
            tls: false,
            deprecate_eof: true,
            auth: MyAuth::NativeOk,
            query: MyQuery::Normal { version: "8.4.0-fake".to_owned() },
        }
    }
}

#[derive(Default, Clone, Debug)]
pub(crate) struct MyObserved {
    pub(crate) client_caps: u32,
    pub(crate) got_ssl_request: bool,
    pub(crate) saw_auth_payload: bool,
    pub(crate) got_rsa_key_request: bool,
    pub(crate) decrypted_secret: Option<Vec<u8>>,
    pub(crate) got_packet_after_local_infile: bool,
    pub(crate) got_after_bad_switch: bool,
    pub(crate) got_com_quit: bool,
    pub(crate) got_auth_response_after_no_ssl: bool,
}

pub(crate) struct FakeMySql {
    pub(crate) addr: SocketAddr,
    observed: Arc<Mutex<MyObserved>>,
    pub(crate) connects: Arc<std::sync::atomic::AtomicUsize>,
    done: Arc<Notify>,
    task: JoinHandle<()>,
}

impl Drop for FakeMySql {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeMySql {
    pub(crate) async fn start(cfg: FakeMyConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let observed = Arc::new(Mutex::new(MyObserved::default()));
        let connects = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let drop_armed = Arc::new(std::sync::atomic::AtomicBool::new(matches!(cfg.query, MyQuery::DropBeforeReplyOnce { .. })));
        let done = Arc::new(Notify::new());
        let (obs_clone, done_clone, c_cnt, armed) =
            (Arc::clone(&observed), Arc::clone(&done), Arc::clone(&connects), Arc::clone(&drop_armed));
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                c_cnt.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let (c, o, d, armed) = (cfg.clone(), Arc::clone(&obs_clone), Arc::clone(&done_clone), Arc::clone(&armed));
                tokio::spawn(async move {
                    let _ = handle_conn(stream, c, o, armed).await;
                    d.notify_waiters();
                });
            }
        });
        Self { addr, observed, connects, done, task }
    }

    pub(crate) async fn wait_observed(&self) -> MyObserved {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), self.done.notified()).await;
        self.observed.lock().unwrap().clone()
    }
}

pub(super) enum Conn {
    Plain(TcpStream),
    Tls(Box<tokio_rustls::server::TlsStream<TcpStream>>),
}

impl Conn {
    pub(super) async fn read_pkt(&mut self) -> std::io::Result<(u8, Vec<u8>)> {
        let mut hdr = [0u8; 4];
        self.read_exact(&mut hdr).await?;
        let len = (hdr[0] as usize) | ((hdr[1] as usize) << 8) | ((hdr[2] as usize) << 16);
        let mut body = vec![0u8; len];
        if len > 0 {
            self.read_exact(&mut body).await?;
        }
        Ok((hdr[3], body))
    }

    async fn read_exact(&mut self, buf: &mut [u8]) -> std::io::Result<()> {
        match self {
            Self::Plain(s) => s.read_exact(buf).await.map(|_| ()),
            Self::Tls(s) => s.read_exact(buf).await.map(|_| ()),
        }
    }

    pub(super) async fn write_pkt(&mut self, seq: u8, body: &[u8]) -> std::io::Result<()> {
        let len = body.len();
        let mut buf = Vec::with_capacity(4 + len);
        buf.extend_from_slice(&[(len & 0xFF) as u8, ((len >> 8) & 0xFF) as u8, ((len >> 16) & 0xFF) as u8, seq]);
        buf.extend_from_slice(body);
        self.write_all(&buf).await
    }

    async fn write_all(&mut self, buf: &[u8]) -> std::io::Result<()> {
        match self {
            Self::Plain(s) => {
                s.write_all(buf).await?;
                s.flush().await
            }
            Self::Tls(s) => {
                s.write_all(buf).await?;
                s.flush().await
            }
        }
    }

    pub(super) async fn write_big_pkt(&mut self, seq: u8, total: usize) -> std::io::Result<()> {
        let hdr = [(total & 0xFF) as u8, ((total >> 8) & 0xFF) as u8, ((total >> 16) & 0xFF) as u8, seq];
        self.write_all(&hdr).await?;
        let chunk = vec![b'a'; 64 * 1024];
        let mut rem = total;
        while rem > 0 {
            let take = rem.min(chunk.len());
            self.write_all(&chunk[..take]).await?;
            rem -= take;
        }
        Ok(())
    }
}

pub(super) fn build_err(errno: u16, msg: &str) -> Vec<u8> {
    let mut out = vec![0xFF];
    out.extend_from_slice(&errno.to_le_bytes());
    out.extend_from_slice(b"#HY000");
    out.extend_from_slice(msg.as_bytes());
    out
}

fn build_greeting(cfg: &FakeMyConfig) -> Vec<u8> {
    let mut caps = CapabilityFlags::CLIENT_LONG_PASSWORD
        | CapabilityFlags::CLIENT_PROTOCOL_41
        | CapabilityFlags::CLIENT_TRANSACTIONS
        | CapabilityFlags::CLIENT_SECURE_CONNECTION
        | CapabilityFlags::CLIENT_PLUGIN_AUTH
        | CapabilityFlags::CLIENT_PLUGIN_AUTH_LENENC_CLIENT_DATA
        | CapabilityFlags::CLIENT_CONNECT_WITH_DB
        | CapabilityFlags::CLIENT_LOCAL_FILES
        | CapabilityFlags::CLIENT_MULTI_STATEMENTS
        | CapabilityFlags::CLIENT_COMPRESS;
    if cfg.deprecate_eof {
        caps |= CapabilityFlags::CLIENT_DEPRECATE_EOF;
    }
    if cfg.tls && !matches!(cfg.greeting, MyGreeting::NoSsl) {
        caps |= CapabilityFlags::CLIENT_SSL;
    }
    let bits = caps.bits();
    let mut p = vec![10];
    p.extend_from_slice(b"8.4.0-fake\0\x01\0\0\0");
    p.extend_from_slice(&DEFAULT_NONCE[..8]);
    p.push(0);
    p.extend_from_slice(&(bits as u16).to_le_bytes());
    p.extend_from_slice(&[UTF8MB4_GENERAL_CI as u8, 2, 0]);
    p.extend_from_slice(&((bits >> 16) as u16).to_le_bytes());
    p.extend_from_slice(&[21, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    p.extend_from_slice(&DEFAULT_NONCE[8..]);
    p.push(0);
    p.extend_from_slice(cfg.plugin.as_bytes());
    p.push(0);
    p
}

fn make_tls_acceptor() -> TlsAcceptor {
    let key = KeyPair::generate().unwrap();
    let cert = CertificateParams::new(vec!["127.0.0.1".to_owned(), "localhost".to_owned()]).unwrap().self_signed(&key).unwrap();
    let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], PrivatePkcs8KeyDer::from(key.serialize_der()).into())
        .unwrap();
    TlsAcceptor::from(Arc::new(cfg))
}

pub(super) fn build_text_result(val: &str, deprecate_eof: bool, long_eof: bool) -> Vec<Vec<u8>> {
    let mut col = Vec::new();
    for field in [b"def".as_slice(), b"", b"", b"", b"v", b""] {
        col.push(field.len() as u8);
        col.extend_from_slice(field);
    }
    col.push(0x0c);
    col.extend_from_slice(&[45, 0, 128, 0, 0, 0, 0xFD, 0, 0, 0, 0, 0]);
    let mut row = vec![val.len() as u8];
    row.extend_from_slice(val.as_bytes());
    let eof = if long_eof { vec![0xFE, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0] } else { vec![0xFE, 0, 0, 2, 0] };
    if deprecate_eof {
        vec![vec![1], col, row, eof]
    } else {
        vec![vec![1], col, vec![0xFE, 0, 0, 2, 0], row, eof]
    }
}

fn extract_auth_slice(body: &[u8]) -> &[u8] {
    if body.len() <= 32 {
        return &[];
    }
    let Some(nul) = body[32..].iter().position(|&b| b == 0) else { return &[] };
    let idx = 32 + nul + 1;
    let Some(&len) = body.get(idx) else { return &[] };
    body.get(idx + 1..idx + 1 + len as usize).unwrap_or(&[])
}

async fn handle_conn(
    stream: TcpStream,
    cfg: FakeMyConfig,
    obs: Arc<Mutex<MyObserved>>,
    drop_armed: Arc<std::sync::atomic::AtomicBool>,
) -> std::io::Result<()> {
    let mut conn = Conn::Plain(stream);
    match &cfg.greeting {
        MyGreeting::Stall => {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            return Ok(());
        }
        MyGreeting::Err1130(msg) => return conn.write_pkt(0, &build_err(1130, msg)).await,
        MyGreeting::Oversized => return conn.write_big_pkt(0, 1024 * 1024 + 1).await,
        MyGreeting::SplitPacket => return conn.write_big_pkt(0, 0xFF_FFFF).await,
        MyGreeting::NoSsl => {
            conn.write_pkt(0, &build_greeting(&cfg)).await?;
            obs.lock().unwrap().got_auth_response_after_no_ssl = conn.read_pkt().await.is_ok();
            return Ok(());
        }
        MyGreeting::Normal => conn.write_pkt(0, &build_greeting(&cfg)).await?,
    }

    let (mut seq, mut body) = conn.read_pkt().await?;
    if body.len() >= 4 {
        let caps = u32::from_le_bytes([body[0], body[1], body[2], body[3]]);
        obs.lock().unwrap().client_caps = caps;
        if cfg.tls && body.len() == 32 && (caps & CapabilityFlags::CLIENT_SSL.bits()) != 0 {
            obs.lock().unwrap().got_ssl_request = true;
            let Conn::Plain(tcp) = conn else { return Ok(()) };
            conn = Conn::Tls(Box::new(make_tls_acceptor().accept(tcp).await?));
            (seq, body) = conn.read_pkt().await?;
        }
    }
    let init_auth = extract_auth_slice(&body);
    obs.lock().unwrap().saw_auth_payload = !init_auth.is_empty();
    let mut next_seq = seq.wrapping_add(1);
    if !handle_auth(&mut conn, &cfg.auth, init_auth, &mut next_seq, &obs).await? {
        return Ok(());
    }
    handle_queries(&mut conn, &cfg.query, cfg.deprecate_eof, &obs, &drop_armed).await
}

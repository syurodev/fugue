//! In-process fake MySQL/MariaDB server for testing security rules and error handling.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use mysql_common::constants::{CapabilityFlags, UTF8MB4_GENERAL_CI};
use rcgen::{CertificateParams, KeyPair};
use rustls::pki_types::PrivatePkcs8KeyDer;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

pub(crate) const DEFAULT_NONCE: &[u8; 20] = b"12345678901234567890";

#[derive(Clone)]
pub(crate) enum MyAuth {
    NativeOk,
    CachingSha2Fast,
    CachingSha2Full { send_rsa_key: bool },
    Sha256 { send_rsa_key: bool },
    Ed25519,
    HostilePlugin(&'static str),
    DoubleSwitch,
    OldAuthSwitch,
    OutOfOrderMoreData,
    RepeatedFullAuth,
    MoreDataAfterFastAuth,
    ErrOnAuth { errno: u16, msg: String },
    StallOnAuth,
}

#[derive(Clone)]
pub(crate) enum MyQuery {
    Normal { version: String },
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
    pub(crate) got_password_bytes: bool,
    pub(crate) got_rsa_key_request: bool,
    pub(crate) got_packet_after_local_infile: bool,
    pub(crate) got_com_quit: bool,
    pub(crate) got_auth_response_after_no_ssl: bool,
}

pub(crate) struct FakeMySql {
    pub(crate) addr: SocketAddr,
    observed: Arc<Mutex<MyObserved>>,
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
        let obs_clone = Arc::clone(&observed);
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let c = cfg.clone();
                let o = Arc::clone(&obs_clone);
                tokio::spawn(async move {
                    let _ = handle_conn(stream, c, o).await;
                });
            }
        });
        Self { addr, observed, task }
    }

    pub(crate) fn observed(&self) -> MyObserved {
        self.observed.lock().unwrap().clone()
    }
}

enum Conn {
    Plain(TcpStream),
    Tls(Box<tokio_rustls::server::TlsStream<TcpStream>>),
}

impl Conn {
    async fn read_pkt(&mut self) -> std::io::Result<(u8, Vec<u8>)> {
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

    async fn write_pkt(&mut self, seq: u8, body: &[u8]) -> std::io::Result<()> {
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
}

fn build_err(errno: u16, msg: &str) -> Vec<u8> {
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

fn write_lenenc(out: &mut Vec<u8>, s: &[u8]) {
    out.push(s.len() as u8);
    out.extend_from_slice(s);
}

fn build_text_result(val: &str, deprecate_eof: bool) -> Vec<Vec<u8>> {
    let mut col = Vec::new();
    for field in [b"def".as_slice(), b"", b"", b"", b"v", b""] {
        write_lenenc(&mut col, field);
    }
    col.push(0x0c);
    col.extend_from_slice(&[45, 0, 128, 0, 0, 0, 0xFD, 0, 0, 0, 0, 0]);
    let mut row = Vec::new();
    write_lenenc(&mut row, val.as_bytes());
    if deprecate_eof {
        vec![vec![1], col, row, vec![0xFE, 0, 0, 2, 0]]
    } else {
        vec![vec![1], col, vec![0xFE, 0, 0, 2, 0], row, vec![0xFE, 0, 0, 2, 0]]
    }
}

async fn handle_conn(stream: TcpStream, cfg: FakeMyConfig, obs: Arc<Mutex<MyObserved>>) -> std::io::Result<()> {
    let mut conn = Conn::Plain(stream);
    match &cfg.greeting {
        MyGreeting::Stall => {
            return {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                Ok(())
            }
        }
        MyGreeting::Err1130(msg) => return conn.write_pkt(0, &build_err(1130, msg)).await,
        MyGreeting::Oversized => return conn.write_all(&[1, 0, 0x10, 0]).await,
        MyGreeting::SplitPacket => return conn.write_all(&[0xFF, 0xFF, 0xFF, 0]).await,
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
            let tls_stream = make_tls_acceptor().accept(tcp).await?;
            conn = Conn::Tls(Box::new(tls_stream));
            let next = conn.read_pkt().await?;
            seq = next.0;
            body = next.1;
        }
    }
    if body.len() > 32 {
        if let Some(nul) = body[32..].iter().position(|&b| b == 0) {
            if let Some(&auth_len) = body.get(32 + nul + 1) {
                obs.lock().unwrap().got_password_bytes = auth_len > 0;
            }
        }
    }
    let mut next_seq = seq.wrapping_add(1);
    match &cfg.auth {
        MyAuth::NativeOk => conn.write_pkt(next_seq, &[0x00, 0, 0, 2, 0, 0, 0]).await?,
        MyAuth::CachingSha2Fast => {
            conn.write_pkt(next_seq, &[0x01, 0x03]).await?;
            conn.write_pkt(next_seq.wrapping_add(1), &[0x00, 0, 0, 2, 0, 0, 0]).await?;
        }
        MyAuth::CachingSha2Full { send_rsa_key } => {
            conn.write_pkt(next_seq, &[0x01, 0x04]).await?;
            next_seq = next_seq.wrapping_add(1);
            let (_, resp) = conn.read_pkt().await?;
            next_seq = next_seq.wrapping_add(1);
            if resp == [0x02] {
                obs.lock().unwrap().got_rsa_key_request = true;
                if *send_rsa_key {
                    conn.write_pkt(next_seq, &[0x01, b'B']).await?;
                    next_seq = next_seq.wrapping_add(1);
                    let _ = conn.read_pkt().await?;
                }
            }
            conn.write_pkt(next_seq, &[0x00, 0, 0, 2, 0, 0, 0]).await?;
        }
        MyAuth::Sha256 { send_rsa_key } => {
            if *send_rsa_key {
                obs.lock().unwrap().got_rsa_key_request = true;
                conn.write_pkt(next_seq, &[0x01, b'B']).await?;
                next_seq = next_seq.wrapping_add(1);
                let _ = conn.read_pkt().await?;
            }
            conn.write_pkt(next_seq, &[0x00, 0, 0, 2, 0, 0, 0]).await?;
        }
        MyAuth::Ed25519 => {
            let mut sw = b"\xFEclient_ed25519\0".to_vec();
            sw.extend_from_slice(&[7u8; 32]);
            conn.write_pkt(next_seq, &sw).await?;
            let (_, sig) = conn.read_pkt().await?;
            obs.lock().unwrap().got_password_bytes = !sig.is_empty();
            conn.write_pkt(next_seq.wrapping_add(2), &[0x00, 0, 0, 2, 0, 0, 0]).await?;
        }
        MyAuth::HostilePlugin(name) => {
            let mut sw = vec![0xFE];
            sw.extend_from_slice(name.as_bytes());
            sw.push(0);
            sw.extend_from_slice(DEFAULT_NONCE);
            conn.write_pkt(next_seq, &sw).await?;
            obs.lock().unwrap().got_password_bytes = conn.read_pkt().await.is_ok_and(|(_, r)| !r.is_empty());
            return Ok(());
        }
        MyAuth::DoubleSwitch => {
            let mut sw = b"\xFEmysql_native_password\0".to_vec();
            sw.extend_from_slice(DEFAULT_NONCE);
            for i in [0u8, 2u8] {
                conn.write_pkt(next_seq.wrapping_add(i), &sw).await?;
                let _ = conn.read_pkt().await?;
            }
            return Ok(());
        }
        MyAuth::OldAuthSwitch => return conn.write_pkt(next_seq, &[0xFE]).await,
        MyAuth::OutOfOrderMoreData => return conn.write_pkt(next_seq, &[0x01, 0x04]).await,
        MyAuth::RepeatedFullAuth => {
            conn.write_pkt(next_seq, &[0x01, 0x04]).await?;
            let _ = conn.read_pkt().await?;
            return conn.write_pkt(next_seq.wrapping_add(2), &[0x01, 0x04]).await;
        }
        MyAuth::MoreDataAfterFastAuth => {
            conn.write_pkt(next_seq, &[0x01, 0x03]).await?;
            return conn.write_pkt(next_seq.wrapping_add(1), &[0x01, 0x04]).await;
        }
        MyAuth::ErrOnAuth { errno, msg } => return conn.write_pkt(next_seq, &build_err(*errno, msg)).await,
        MyAuth::StallOnAuth => {
            return {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                Ok(())
            }
        }
    }

    loop {
        let Ok((_, cmd)) = conn.read_pkt().await else { return Ok(()) };
        if cmd.first() == Some(&0x01) {
            obs.lock().unwrap().got_com_quit = true;
            return Ok(());
        }
        let sql = String::from_utf8_lossy(cmd.get(1..).unwrap_or(&[]));
        match &cfg.query {
            MyQuery::Normal { version } => {
                let val = if sql.eq_ignore_ascii_case("SELECT 1") { "1" } else { version.as_str() };
                for (i, p) in build_text_result(val, cfg.deprecate_eof).into_iter().enumerate() {
                    conn.write_pkt((i + 1) as u8, &p).await?;
                }
            }
            MyQuery::LocalInfile => {
                conn.write_pkt(1, b"\xFB/etc/passwd").await?;
                if conn.read_pkt().await.is_ok() {
                    obs.lock().unwrap().got_packet_after_local_infile = true;
                }
                return Ok(());
            }
            MyQuery::Err { errno, msg } => return conn.write_pkt(1, &build_err(*errno, msg)).await,
            MyQuery::Oversized => return conn.write_all(&[1, 0, 0x10, 1]).await,
            MyQuery::SplitPacket => return conn.write_all(&[0xFF, 0xFF, 0xFF, 1]).await,
            MyQuery::BadSeq => {
                for (i, p) in build_text_result("1", cfg.deprecate_eof).into_iter().enumerate() {
                    conn.write_pkt(9u8.wrapping_add(i as u8), &p).await?;
                }
            }
        }
    }
}

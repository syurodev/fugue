//! End-to-end mTLS flow tests with password-protected client keys (FUG-731):
//! `TestConnection` (request / Forever / UntilRestart / Never), pool (`list_databases`),
//! session (`open_session` / `run_query`), and agent tools (`agent_test` peeks `Slot::KeyPassword`
//! without consuming it, `agent_query`).

use std::net::SocketAddr;
use std::sync::Arc;

use fugue_platform::errcode::Code;
use rcgen::{CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, SanType};
use russh::keys::ssh_key::LineEnding;
use russh::keys::PrivateKey;
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::CertificateDer;
use rustls::server::WebPkiClientVerifier;
use rustls::{RootCertStore, ServerConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;

use super::certs_keys::{to_pem, TempCertDir};
use super::{draft, secret, Fixture};
use crate::agent::{AgentCall, AgentLimits};
use crate::{Auth, SaveInput, SaveMode, ScopeKind, Secrets, SslChoice, SslMode, TestInput};

const KEY_PW: &str = "mtls-key-pass-731";
const DB_PW: &str = "mtls-db-pass-731";
const WS: &str = "ws-mtls";

struct MtlsFixture {
    _dir: TempCertDir,
    ca_path: String,
    cert_path: String,
    key_path: String,
    srv_cfg: Arc<ServerConfig>,
}

fn setup_mtls(tag: &str) -> MtlsFixture {
    let dir = TempCertDir::new(tag);

    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let mut ca_dn = DistinguishedName::new();
    ca_dn.push(DnType::CommonName, "mTLS Test CA");
    ca_params.distinguished_name = ca_dn;
    let ca_key = KeyPair::generate().unwrap();
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();
    let ca_pem = to_pem("CERTIFICATE", ca_cert.der());
    let ca_path = dir.write("ca.pem", &ca_pem);
    let issuer = Issuer::new(ca_params, ca_key);

    let mut srv_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    srv_params.subject_alt_names = vec![SanType::IpAddress("127.0.0.1".parse().unwrap())];
    srv_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let srv_key = KeyPair::generate().unwrap();
    let srv_cert = srv_params.signed_by(&srv_key, &issuer).unwrap();

    let cli_ssh =
        PrivateKey::random(&mut russh::keys::key::safe_rng(), russh::keys::Algorithm::Ecdsa { curve: russh::keys::EcdsaCurve::NistP256 })
            .unwrap();
    let cli_pkcs8 = russh::keys::pkcs8::encode_pkcs8(&cli_ssh).unwrap();
    let cli_kp = KeyPair::from_pkcs8_der_and_sign_algo(
        &rustls::pki_types::PrivatePkcs8KeyDer::from(cli_pkcs8.as_slice()),
        &rcgen::PKCS_ECDSA_P256_SHA256,
    )
    .unwrap();
    let mut cli_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    cli_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    let cli_cert = cli_params.signed_by(&cli_kp, &issuer).unwrap();

    let cert_path = dir.write("cli.crt", &to_pem("CERTIFICATE", cli_cert.der()));
    let enc_cli = cli_ssh.encrypt(&mut russh::keys::key::safe_rng(), KEY_PW).unwrap();
    let key_path = dir.write("cli.key", &enc_cli.to_openssh(LineEnding::LF).unwrap());

    let mut roots = RootCertStore::empty();
    for cert in CertificateDer::pem_slice_iter(ca_pem.as_bytes()) {
        roots.add(cert.unwrap()).unwrap();
    }
    let provider = Arc::new(aws_lc_rs::default_provider());
    let client_verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider)).build().unwrap();
    let srv_certs = vec![CertificateDer::from(srv_cert.der().to_vec())];
    let srv_priv = rustls::pki_types::PrivateKeyDer::Pkcs8(srv_key.serialize_der().into());
    let srv_cfg = Arc::new(
        ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_client_cert_verifier(client_verifier)
            .with_single_cert(srv_certs, srv_priv)
            .unwrap(),
    );
    MtlsFixture { _dir: dir, ca_path, cert_path, key_path, srv_cfg }
}

struct MtlsPgServer {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Drop for MtlsPgServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn write_frame<S: AsyncWriteExt + Unpin>(s: &mut S, tag: u8, body: &[u8]) -> std::io::Result<()> {
    let len = i32::try_from(body.len() + 4).unwrap();
    s.write_u8(tag).await?;
    s.write_all(&len.to_be_bytes()).await?;
    s.write_all(body).await?;
    s.flush().await
}

async fn send_param<S: AsyncWriteExt + Unpin>(s: &mut S, k: &str, v: &str) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.extend_from_slice(k.as_bytes());
    b.push(0);
    b.extend_from_slice(v.as_bytes());
    b.push(0);
    write_frame(s, b'S', &b).await
}

async fn send_row_desc<S: AsyncWriteExt + Unpin>(s: &mut S, col: &str) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.extend_from_slice(&1i16.to_be_bytes());
    b.extend_from_slice(col.as_bytes());
    b.push(0);
    b.extend_from_slice(&0u32.to_be_bytes());
    b.extend_from_slice(&0i16.to_be_bytes());
    b.extend_from_slice(&25u32.to_be_bytes());
    b.extend_from_slice(&(-1i16).to_be_bytes());
    b.extend_from_slice(&(-1i32).to_be_bytes());
    b.extend_from_slice(&0i16.to_be_bytes());
    write_frame(s, b'T', &b).await
}

async fn send_row<S: AsyncWriteExt + Unpin>(s: &mut S, val: &str) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.extend_from_slice(&1i16.to_be_bytes());
    b.extend_from_slice(&i32::try_from(val.len()).unwrap().to_be_bytes());
    b.extend_from_slice(val.as_bytes());
    write_frame(s, b'D', &b).await
}

async fn read_startup<S: AsyncReadExt + Unpin>(s: &mut S) -> std::io::Result<i32> {
    let mut hdr = [0u8; 8];
    s.read_exact(&mut hdr).await?;
    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
    let code = i32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    if len > 8 && code != 80_877_103 {
        let mut rest = vec![0u8; len - 8];
        s.read_exact(&mut rest).await?;
    }
    Ok(code)
}

async fn handle_mtls(mut raw: TcpStream, cfg: Arc<ServerConfig>) -> std::io::Result<()> {
    if read_startup(&mut raw).await? != 80_877_103 {
        return Ok(());
    }
    raw.write_all(b"S").await?;
    raw.flush().await?;
    let mut s = TlsAcceptor::from(cfg).accept(raw).await?;
    let _ = read_startup(&mut s).await?;
    // Require MD5 password auth inside TLS to verify DB password was also delivered.
    let salt = [0x11u8, 0x22, 0x33, 0x44];
    let mut auth_req = 5i32.to_be_bytes().to_vec();
    auth_req.extend_from_slice(&salt);
    write_frame(&mut s, b'R', &auth_req).await?;
    let tag = s.read_u8().await?;
    let plen = s.read_i32().await? as usize;
    let mut pbuf = vec![0u8; plen.saturating_sub(4)];
    s.read_exact(&mut pbuf).await?;
    let got = std::str::from_utf8(pbuf.split(|&b| b == 0).next().unwrap_or(&[])).unwrap_or("");
    let want = postgres_protocol::authentication::md5_hash(b"app", DB_PW.as_bytes(), salt);
    if tag != b'p' || got != want {
        let mut e = b"SFATAL\0C28P01\0Mbad password\0\0".to_vec();
        let _ = write_frame(&mut s, b'E', &e).await;
        e.clear();
        return Ok(());
    }
    write_frame(&mut s, b'R', &0i32.to_be_bytes()).await?;
    send_param(&mut s, "client_encoding", "UTF8").await?;
    send_param(&mut s, "standard_conforming_strings", "on").await?;
    write_frame(&mut s, b'K', &[0, 0, 0, 1, 0, 0, 0, 2]).await?;
    write_frame(&mut s, b'Z', b"I").await?;

    let mut cur_sql = String::new();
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
                if q.contains("pg_database") {
                    send_row_desc(&mut s, "datname").await?;
                    send_row(&mut s, "postgres").await?;
                    write_frame(&mut s, b'C', b"SELECT 1\0").await?;
                } else if q.starts_with("SHOW server_version") {
                    send_row_desc(&mut s, "server_version").await?;
                    send_row(&mut s, "17.2-mtls").await?;
                    write_frame(&mut s, b'C', b"SHOW\0").await?;
                } else if q.starts_with("SELECT") {
                    send_row_desc(&mut s, "v").await?;
                    send_row(&mut s, "1").await?;
                    write_frame(&mut s, b'C', b"SELECT 1\0").await?;
                } else {
                    if q.starts_with("BEGIN") {
                        tx = b'T';
                    } else if q.starts_with("ROLLBACK") || q.starts_with("COMMIT") {
                        tx = b'I';
                    }
                    write_frame(&mut s, b'C', b"OK\0").await?;
                }
                write_frame(&mut s, b'Z', &[tx]).await?;
            }
            b'P' => {
                let first = body.iter().position(|&b| b == 0).unwrap_or(0);
                let after = &body[first + 1..];
                let q_end = after.iter().position(|&b| b == 0).unwrap_or(after.len());
                cur_sql = String::from_utf8_lossy(&after[..q_end]).into_owned();
                write_frame(&mut s, b'1', &[]).await?;
            }
            b'B' => write_frame(&mut s, b'2', &[]).await?,
            b'D' => send_row_desc(&mut s, if cur_sql.contains("pg_has_role") { "bool" } else { "v" }).await?,
            b'C' => write_frame(&mut s, b'3', &[]).await?,
            b'E' => {
                let val = if cur_sql.contains("pg_has_role") {
                    "f"
                } else if cur_sql.contains("current_database") {
                    "postgres"
                } else {
                    "ok"
                };
                send_row(&mut s, val).await?;
                write_frame(&mut s, b'C', b"SELECT 1\0").await?;
            }
            b'S' => write_frame(&mut s, b'Z', &[tx]).await?,
            _ => {}
        }
    }
    Ok(())
}

impl MtlsPgServer {
    async fn start(cfg: Arc<ServerConfig>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let cfg = Arc::clone(&cfg);
                tokio::spawn(async move {
                    let _ = handle_mtls(stream, cfg).await;
                });
            }
        });
        Self { addr, task }
    }
}

fn mtls_draft(m: &MtlsFixture, name: &str, port: u16, save_mode: SaveMode) -> crate::Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = "app".to_owned();
    d.settings.ssl_ca_path = m.ca_path.clone();
    d.settings.ssl_cert_path = m.cert_path.clone();
    d.settings.ssl_key_path = m.key_path.clone();
    d.ssl_mode = SslChoice::Mode(SslMode::VerifyFull);
    d.auth = Some(Auth::UserPassword);
    d.save_mode = Some(save_mode);
    d.scope_kind = Some(ScopeKind::Workspace);
    d.workspace_id = WS.to_owned();
    d
}

#[tokio::test]
async fn encrypted_client_key_works_across_test_pool_session_and_agent_tools() {
    let m = setup_mtls("flows");
    let srv = MtlsPgServer::start(Arc::clone(&m.srv_cfg)).await;
    let f = Fixture::new().await;

    // 1. SaveMode::Forever: TestConnection (stored), pool list_databases, session, agent_test, agent_query.
    let saved =
        f.db.save(SaveInput {
            draft: mtls_draft(&m, "mtls-forever", srv.addr.port(), SaveMode::Forever),
            secrets: Secrets { password: secret(DB_PW), key_password: secret(KEY_PW) },
            ..Default::default()
        })
        .await
        .unwrap();

    let mut d_test = mtls_draft(&m, "mtls-forever", srv.addr.port(), SaveMode::Forever);
    d_test.id = saved.id.clone();
    let res = f
        .db
        .test_connection(TestInput { draft: d_test, workspace_id: WS.to_owned(), ..Default::default() }, CancellationToken::new(), |_| {})
        .await
        .unwrap();
    assert!(res.ok, "stored Forever TestConnection failed: {:?}", res.failed);
    assert_eq!(f.db.list_databases(&saved.id, WS).await.unwrap(), vec!["postgres"]);
    let sess = f.db.open_session(&saved.id, WS, "").await.unwrap();
    let run_in = crate::RunInput {
        session_id: sess.session_id.clone(),
        workspace_id: WS.to_owned(),
        sql: "SELECT 1".to_owned(),
        page_rows: 10,
        acknowledged_warning: false,
    };
    assert_eq!(f.db.run_query(run_in).await.unwrap().results[0].rows.len(), 1);
    f.db.close_session(&sess.session_id, WS).await.unwrap();
    let at = f.db.agent_test(&saved.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap();
    assert!(at.ok, "agent_test failed: {:?}", at.steps);
    let call = AgentCall {
        conn: &saved,
        workspace_id: WS,
        session_id: "sess-mtls",
        sql: "SELECT 1",
        limits: AgentLimits::default(),
        mask: None,
        cancel: CancellationToken::new(),
    };
    assert_eq!(f.db.agent_query(call).await.unwrap().rows.len(), 1);

    // 2. SaveMode::Never: agent_test peeks key_password without consuming it, then pool consumes it.
    let never_d = mtls_draft(&m, "mtls-never", srv.addr.port(), SaveMode::Never);
    let never = f.db.save(SaveInput { draft: never_d.clone(), ..Default::default() }).await.unwrap();
    f.db.provide_secret(&never.id, WS, Secrets { password: secret(DB_PW), key_password: secret(KEY_PW) }, None).await.unwrap();
    let n1 = f.db.agent_test(&never.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap();
    assert!(n1.ok, "first agent_test on Never failed: {:?}", n1.steps);
    let n2 = f.db.agent_test(&never.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap();
    assert!(n2.ok, "second agent_test must still peek unconsumed key_password: {:?}", n2.steps);
    let req_in = TestInput {
        draft: never_d.clone(),
        workspace_id: WS.to_owned(),
        secrets: Secrets { password: secret(DB_PW), key_password: secret(KEY_PW) },
        ..Default::default()
    };
    let req_test = f.db.test_connection(req_in, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(req_test.ok, "request key_password TestConnection failed: {:?}", req_test.failed);
    assert_eq!(f.db.list_databases(&never.id, WS).await.unwrap(), vec!["postgres"]);
    let n3 = f.db.agent_test(&never.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap();
    assert!(n3.ok, "agent_test with open pool must use pool key_password: {:?}", n3.steps);
    let bad_in = TestInput {
        draft: never_d,
        workspace_id: WS.to_owned(),
        secrets: Secrets { password: secret(DB_PW), key_password: secret("wrong-key-pw") },
        ..Default::default()
    };
    let bad = f.db.test_connection(bad_in, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(!bad.ok && bad.failed.unwrap().error_code == Some(Code::DatabaseFileInvalid));

    // 4. SaveMode::UntilRestart works for TestConnection and list_databases.
    let restart =
        f.db.save(SaveInput {
            draft: mtls_draft(&m, "mtls-restart", srv.addr.port(), SaveMode::UntilRestart),
            secrets: Secrets { password: secret(DB_PW), key_password: secret(KEY_PW) },
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(f.db.list_databases(&restart.id, WS).await.unwrap(), vec!["postgres"]);
}

//! Generated certificate verification tests (`rcgen`) covering `require`, `verify-ca`,
//! `verify-full`, SCRAM-SHA-256-PLUS, edge cases, and confined client cert/key/CA file checks.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use fugue_platform::errcode::{Code, Error};
use fugue_storage::rusqlite::Connection as Sqlite;
use rcgen::{BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, SanType};
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::ServerConfig;
use tokio_util::sync::CancellationToken;

use super::fake_pg::{AuthBehavior, FakePg, FakePgConfig, SslBehavior};
use super::{draft, global, secret, Fixture, CANARY};
use crate::{Answer, Auth, Scope, Secrets, SshConfigs, SslChoice, SslMode, TestInput, TestStep, TunnelForward};

fn to_pem(label: &str, der: &[u8]) -> String {
    let encoded = B64.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in encoded.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn make_ca(name: &str) -> (rcgen::Certificate, CertificateParams, KeyPair) {
    let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, name);
    params.distinguished_name = dn;
    let key = KeyPair::generate().unwrap();
    let cert = params.self_signed(&key).unwrap();
    (cert, params, key)
}

fn make_leaf(issuer: &Issuer<'_, KeyPair>, sans: Vec<SanType>, cn: &str, expired: bool, server_auth: bool) -> (Vec<u8>, String, String) {
    let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
    params.subject_alt_names = sans;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, cn);
    params.distinguished_name = dn;
    if expired {
        params.not_before = (SystemTime::now() - Duration::from_secs(7200)).into();
        params.not_after = (SystemTime::now() - Duration::from_secs(3600)).into();
    } else {
        params.not_before = (SystemTime::now() - Duration::from_secs(3600)).into();
        params.not_after = (SystemTime::now() + Duration::from_secs(86400)).into();
    }
    if server_auth {
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    } else {
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    }
    let key = KeyPair::generate().unwrap();
    let cert = params.signed_by(&key, issuer).unwrap();
    (cert.der().to_vec(), to_pem("CERTIFICATE", cert.der()), to_pem("PRIVATE KEY", &key.serialize_der()))
}

fn server_cfg(leaf_pem: &str, key_pem: &str) -> Arc<ServerConfig> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(leaf_pem.as_bytes()).map(|r| r.unwrap()).collect();
    let key = PrivateKeyDer::from_pem_slice(key_pem.as_bytes()).unwrap();
    let provider = Arc::new(aws_lc_rs::default_provider());
    let cfg = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .unwrap();
    Arc::new(cfg)
}

fn write_pem(dir: &Path, name: &str, content: &str) -> String {
    let p = dir.join(name);
    fs::write(&p, content).unwrap();
    p.to_string_lossy().into_owned()
}

async fn test_tls(port: u16, host: &str, mode: SslMode, ca_path: String) -> (bool, Option<Code>, Option<TestStep>) {
    let f = Fixture::new().await;
    let mut d = draft("tls-test");
    d.settings.host = host.to_owned();
    d.port = u32::from(port);
    d.ssl_mode = SslChoice::Mode(mode);
    d.auth = Some(Auth::None);
    d.settings.ssl_ca_path = ca_path;
    let res = f.db.test_connection(TestInput { draft: d, ..TestInput::default() }, CancellationToken::new(), |_| {}).await.unwrap();
    (res.ok, res.failed.as_ref().and_then(|e| e.error_code), res.failed.as_ref().map(|e| e.step))
}

#[tokio::test]
async fn verify_ca_and_verify_full_and_require_matrix() {
    let dir = std::env::temp_dir().join(format!("fugue-db-certs-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let (ca_cert, ca_params, ca_key) = make_ca("Test Root CA");
    let (other_ca, _, _) = make_ca("Other Root CA");
    let ca_pem_path = write_pem(&dir, "ca.pem", &to_pem("CERTIFICATE", ca_cert.der()));
    let other_ca_path = write_pem(&dir, "other_ca.pem", &to_pem("CERTIFICATE", other_ca.der()));
    let issuer = Issuer::new(ca_params, ca_key);

    // 1. Trusted chain with wrong DNS name.
    let wrong_san = vec![SanType::DnsName("wrong.example.test".try_into().unwrap())];
    let (leaf_der, leaf_pem, leaf_key) = make_leaf(&issuer, wrong_san.clone(), "wrong.example.test", false, true);
    let srv = FakePg::start(FakePgConfig {
        ssl: SslBehavior::Accept { config: server_cfg(&leaf_pem, &leaf_key), leaf_der },
        ..Default::default()
    })
    .await;
    assert!(test_tls(srv.addr.port(), "127.0.0.1", SslMode::Require, String::new()).await.0);
    assert!(test_tls(srv.addr.port(), "127.0.0.1", SslMode::Require, ca_pem_path.clone()).await.0);
    assert!(test_tls(srv.addr.port(), "127.0.0.1", SslMode::VerifyCa, ca_pem_path.clone()).await.0);
    assert_eq!(test_tls(srv.addr.port(), "127.0.0.1", SslMode::VerifyFull, ca_pem_path.clone()).await.1, Some(Code::DatabaseTLSFailed));

    // 2. Untrusted chain with wrong name -> verify-ca MUST refuse.
    assert_eq!(test_tls(srv.addr.port(), "127.0.0.1", SslMode::VerifyCa, other_ca_path).await.1, Some(Code::DatabaseTLSFailed));

    // 3. Expired with wrong name -> verify-ca MUST refuse.
    let (exp_der, exp_pem, exp_key) = make_leaf(&issuer, wrong_san.clone(), "wrong.example.test", true, true);
    let exp_srv = FakePg::start(FakePgConfig {
        ssl: SslBehavior::Accept { config: server_cfg(&exp_pem, &exp_key), leaf_der: exp_der },
        ..Default::default()
    })
    .await;
    assert_eq!(test_tls(exp_srv.addr.port(), "127.0.0.1", SslMode::VerifyCa, ca_pem_path.clone()).await.1, Some(Code::DatabaseTLSFailed));

    // 4. Self-signed (not trusted by CA) with wrong name -> verify-ca MUST refuse.
    let self_params = CertificateParams::new(vec!["wrong.example.test".to_owned()]).unwrap();
    let self_key = KeyPair::generate().unwrap();
    let self_cert = self_params.self_signed(&self_key).unwrap();
    let self_srv = FakePg::start(FakePgConfig {
        ssl: SslBehavior::Accept {
            config: server_cfg(&to_pem("CERTIFICATE", self_cert.der()), &to_pem("PRIVATE KEY", &self_key.serialize_der())),
            leaf_der: self_cert.der().to_vec(),
        },
        ..Default::default()
    })
    .await;
    assert_eq!(test_tls(self_srv.addr.port(), "127.0.0.1", SslMode::VerifyCa, ca_pem_path.clone()).await.1, Some(Code::DatabaseTLSFailed));

    // 5. Missing serverAuth EKU with wrong name -> verify-ca MUST refuse.
    let (no_eku_der, no_eku_pem, no_eku_key) = make_leaf(&issuer, wrong_san, "wrong.example.test", false, false);
    let no_eku_srv = FakePg::start(FakePgConfig {
        ssl: SslBehavior::Accept { config: server_cfg(&no_eku_pem, &no_eku_key), leaf_der: no_eku_der },
        ..Default::default()
    })
    .await;
    assert_eq!(
        test_tls(no_eku_srv.addr.port(), "127.0.0.1", SslMode::VerifyCa, ca_pem_path.clone()).await.1,
        Some(Code::DatabaseTLSFailed)
    );

    // 6. Edge case: leaf with no SAN (CN only).
    let (cn_der, cn_pem, cn_key) = make_leaf(&issuer, vec![], "127.0.0.1", false, true);
    let cn_srv = FakePg::start(FakePgConfig {
        ssl: SslBehavior::Accept { config: server_cfg(&cn_pem, &cn_key), leaf_der: cn_der },
        ..Default::default()
    })
    .await;
    let cn_full = test_tls(cn_srv.addr.port(), "127.0.0.1", SslMode::VerifyFull, ca_pem_path.clone()).await;
    let cn_ca = test_tls(cn_srv.addr.port(), "127.0.0.1", SslMode::VerifyCa, ca_pem_path.clone()).await;
    // webpki refuses CN-only under verify-full and accepts under verify-ca (since NotValidForName is allowed).
    assert_eq!(cn_full.1, Some(Code::DatabaseTLSFailed));
    assert!(cn_ca.0);

    // 7. Edge case: IP host with DNS SAN only (no IP SAN).
    let dns_only = vec![SanType::DnsName("db.example.test".try_into().unwrap())];
    let (ip_der, ip_pem, ip_key) = make_leaf(&issuer, dns_only, "db.example.test", false, true);
    let ip_srv = FakePg::start(FakePgConfig {
        ssl: SslBehavior::Accept { config: server_cfg(&ip_pem, &ip_key), leaf_der: ip_der },
        ..Default::default()
    })
    .await;
    let ip_full = test_tls(ip_srv.addr.port(), "127.0.0.1", SslMode::VerifyFull, ca_pem_path).await;
    assert_eq!(ip_full.1, Some(Code::DatabaseTLSFailed));

    // 8. Edge case: self-signed server cert that IS itself the CA file (`openssl req -x509` style).
    let mut x509_params = CertificateParams::new(vec![]).unwrap();
    x509_params.subject_alt_names = vec![SanType::IpAddress("127.0.0.1".parse().unwrap())];
    x509_params.is_ca = IsCa::NoCa;
    let x509_key = KeyPair::generate().unwrap();
    let x509_cert = x509_params.self_signed(&x509_key).unwrap();
    let x509_pem = to_pem("CERTIFICATE", x509_cert.der());
    let x509_ca_path = write_pem(&dir, "self_as_ca.pem", &x509_pem);
    let x509_srv = FakePg::start(FakePgConfig {
        ssl: SslBehavior::Accept {
            config: server_cfg(&x509_pem, &to_pem("PRIVATE KEY", &x509_key.serialize_der())),
            leaf_der: x509_cert.der().to_vec(),
        },
        ..Default::default()
    })
    .await;
    let self_as_ca_full = test_tls(x509_srv.addr.port(), "127.0.0.1", SslMode::VerifyFull, x509_ca_path).await;
    // rustls-webpki 0.103.17 accepts a self-signed leaf with matching IP SAN when loaded as the CA file.
    assert!(self_as_ca_full.0, "expected ok, got: {self_as_ca_full:?}");

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn scram_sha256_plus_used_over_tls_when_offered() {
    let dir = std::env::temp_dir().join(format!("fugue-db-scram-plus-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let (ca_cert, ca_params, ca_key) = make_ca("SCRAM Root CA");
    let ca_pem_path = write_pem(&dir, "ca.pem", &to_pem("CERTIFICATE", ca_cert.der()));
    let issuer = Issuer::new(ca_params, ca_key);
    let ip_san = vec![SanType::IpAddress("127.0.0.1".parse().unwrap())];
    let (leaf_der, leaf_pem, leaf_key) = make_leaf(&issuer, ip_san, "127.0.0.1", false, true);
    let srv = FakePg::start(FakePgConfig {
        ssl: SslBehavior::Accept { config: server_cfg(&leaf_pem, &leaf_key), leaf_der },
        auth: AuthBehavior::Scram { password: CANARY.to_owned(), offer_plus: true, bad_server_sig: false },
        ..Default::default()
    })
    .await;
    let f = Fixture::new().await;
    let mut d = draft("scram-plus");
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(srv.addr.port());
    d.ssl_mode = SslChoice::Mode(SslMode::VerifyFull);
    d.settings.ssl_ca_path = ca_pem_path;
    let input = TestInput { draft: d, secrets: Secrets { password: secret(CANARY), ..Secrets::default() }, ..TestInput::default() };
    let res = f.db.test_connection(input, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(res.ok);
    assert_eq!(srv.observed().chosen_sasl_mech.as_deref(), Some("SCRAM-SHA-256-PLUS"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn confined_files_reject_missing_oversized_and_encrypted_keys() {
    let dir = std::env::temp_dir().join(format!("fugue-db-files-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    // Missing file.
    let err = crate::tls::files::read_confined(&dir.join("missing.pem")).err().unwrap();
    assert_eq!(err.code(), Code::DatabaseFileInvalid);

    // > 1 MiB file.
    let big = dir.join("big.pem");
    fs::write(&big, vec![b'a'; 1024 * 1024 + 1]).unwrap();
    let err_big = crate::tls::files::read_confined(&big).err().unwrap();
    assert_eq!(err_big.code(), Code::DatabaseFileInvalid);

    // Encrypted key refused with database.file_invalid.
    let enc_key = write_pem(&dir, "enc.key", "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----\n");
    let cert_p = write_pem(&dir, "client.crt", "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n");
    let mut c = crate::validate::normalize(&draft("enc")).unwrap();
    c.ssl_mode = SslMode::Require;
    c.settings.ssl_cert_path = cert_p;
    c.settings.ssl_key_path = enc_key;
    let err_enc = crate::tls::build_config_blocking(&c, Path::new(""), b"").err().unwrap();
    assert_eq!(err_enc.code(), Code::DatabaseFileInvalid);

    // Non-regular file (directory) refused.
    let err_dir = crate::tls::files::read_confined(&dir).err().unwrap();
    assert_eq!(err_dir.code(), Code::DatabaseFileInvalid);

    // Valid client cert + key pair succeeds.
    let (ca_cert, ca_params, ca_key) = make_ca("Client Root CA");
    let ca_path = write_pem(&dir, "client_ca.pem", &to_pem("CERTIFICATE", ca_cert.der()));
    let issuer = Issuer::new(ca_params, ca_key);
    let (_, cli_pem, cli_key) = make_leaf(&issuer, vec![], "app-client", false, false);
    c.settings.ssl_ca_path = ca_path;
    c.settings.ssl_cert_path = write_pem(&dir, "valid_cli.crt", &cli_pem);
    c.settings.ssl_key_path = write_pem(&dir, "valid_cli.key", &cli_key);
    assert!(crate::tls::build_config_blocking(&c, Path::new(""), b"").is_ok());

    let _ = fs::remove_dir_all(&dir);
}

struct LoopbackTunnel(std::net::SocketAddr);

impl SshConfigs for LoopbackTunnel {
    fn scope(&self, _conn: &Sqlite, _config_id: &str, _workspace_id: &str) -> Result<Scope, Error> {
        Ok(global())
    }

    fn forward<'a>(&'a self, _id: &'a str, _ws: &'a str, _host: &'a str, _port: u16) -> Answer<'a, Result<TunnelForward, Error>> {
        let addr = self.0;
        Box::pin(async move { Ok(TunnelForward::new(addr, ())) })
    }
}

#[tokio::test]
async fn verify_full_through_tunnel_checks_real_host_not_loopback() {
    let dir = std::env::temp_dir().join(format!("fugue-db-tunnel-tls-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let (ca_cert, ca_params, ca_key) = make_ca("Tunnel Root CA");
    let ca_pem_path = write_pem(&dir, "ca.pem", &to_pem("CERTIFICATE", ca_cert.der()));
    let issuer = Issuer::new(ca_params, ca_key);

    // Server presenting the real database hostname -> MUST succeed through tunnel.
    let real_san = vec![SanType::DnsName("db.example.test".try_into().unwrap())];
    let (real_der, real_pem, real_key) = make_leaf(&issuer, real_san, "db.example.test", false, true);
    let real_srv = FakePg::start(FakePgConfig {
        ssl: SslBehavior::Accept { config: server_cfg(&real_pem, &real_key), leaf_der: real_der },
        ..Default::default()
    })
    .await;
    let f_real = Fixture::locked(Some(Arc::new(LoopbackTunnel(real_srv.addr))));
    f_real.unlock().await;
    let mut d = draft("tun-real");
    d.settings.host = "db.example.test".to_owned();
    d.port = 5432;
    d.auth = Some(Auth::None);
    d.ssl_mode = SslChoice::Mode(SslMode::VerifyFull);
    d.settings.ssl_ca_path = ca_pem_path.clone();
    d.settings.ssh_config_id = "ssh-tun".to_owned();
    let ok_res =
        f_real.db.test_connection(TestInput { draft: d.clone(), ..TestInput::default() }, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(ok_res.ok, "expected ok, got: {:?}", ok_res.failed);

    // Server presenting 127.0.0.1 instead of db.example.test -> MUST fail verify-full through tunnel.
    let ip_san = vec![SanType::IpAddress("127.0.0.1".parse().unwrap())];
    let (ip_der, ip_pem, ip_key) = make_leaf(&issuer, ip_san, "127.0.0.1", false, true);
    let ip_srv = FakePg::start(FakePgConfig {
        ssl: SslBehavior::Accept { config: server_cfg(&ip_pem, &ip_key), leaf_der: ip_der },
        ..Default::default()
    })
    .await;
    let f_ip = Fixture::locked(Some(Arc::new(LoopbackTunnel(ip_srv.addr))));
    f_ip.unlock().await;
    let bad_res = f_ip.db.test_connection(TestInput { draft: d, ..TestInput::default() }, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(!bad_res.ok);
    assert_eq!(bad_res.failed.unwrap().error_code, Some(Code::DatabaseTLSFailed));

    let _ = fs::remove_dir_all(&dir);
}

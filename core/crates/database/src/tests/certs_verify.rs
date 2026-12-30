//! Security tests for RSASSA-PSS `tls-server-end-point` digests, `require` with a CA file, and
//! mismatched handshake signatures across all TLS verifiers on TLS 1.2 and TLS 1.3.

use std::fs;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use fugue_platform::errcode::Code;
use rcgen::{BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, SanType};
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{ProtocolVersion, ServerConfig};
use tokio_util::sync::CancellationToken;

use super::fake_pg::{FakePg, FakePgConfig, SslBehavior};
use super::{draft, Fixture};
use crate::tls::cert_hash::tls_server_end_point;
use crate::{Auth, SslChoice, SslMode, TestInput, TestStep};

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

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

#[test]
fn tls_server_end_point_matches_openssl_digests() {
    let rsa256 = include_bytes!("../../testdata/cert-rsa-sha256.der");
    let rsa384 = include_bytes!("../../testdata/cert-rsa-sha384.der");
    let pss384 = include_bytes!("../../testdata/cert-rsapss-sha384.der");

    assert_eq!(to_hex(&tls_server_end_point(rsa256)), "f55a157bcc3a5924f53c63f334bc2df960f5cfb604980cfd4180648566147f5b");
    assert_eq!(
        to_hex(&tls_server_end_point(rsa384)),
        "64664ba30a7d7dc308ccc584828f7c1913e1092cd7efa039a31a40141f6e23537a4d72752ad03ee4581283d506eae956"
    );
    assert_eq!(
        to_hex(&tls_server_end_point(pss384)),
        "e66e8050ab3ab377095f9fa7eab0d4e38aa132079e79957f2cf74af94e55101b7a30032a97528fe86551cb2b12a3a72e"
    );
}

#[derive(Debug)]
struct FixedCertResolver(Arc<CertifiedKey>);

impl ResolvesServerCert for FixedCertResolver {
    fn resolve(&self, _client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }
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

fn make_leaf_der(issuer: &Issuer<'_, KeyPair>, san: SanType) -> Vec<u8> {
    let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
    params.subject_alt_names = vec![san];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let key = KeyPair::generate().unwrap();
    params.signed_by(&key, issuer).unwrap().der().to_vec()
}

async fn test_ssl(port: u16, mode: SslMode, ca_path: String) -> (bool, Option<TestStep>, Option<Code>) {
    let f = Fixture::new().await;
    let mut d = draft("verify-test");
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.auth = Some(Auth::None);
    d.ssl_mode = SslChoice::Mode(mode);
    d.settings.ssl_ca_path = ca_path;
    let res = f.db.test_connection(TestInput { draft: d, ..TestInput::default() }, CancellationToken::new(), |_| {}).await.unwrap();
    (res.ok, res.failed.as_ref().map(|e| e.step), res.failed.as_ref().and_then(|e| e.error_code))
}

#[tokio::test]
async fn require_with_ca_file_refuses_untrusted_chain() {
    let dir = std::env::temp_dir().join(format!("fugue-db-req-ca-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let (ca_cert, ca_params, ca_key) = make_ca("Trusted CA");
    let (other_ca, _, _) = make_ca("Other CA");
    let other_ca_path = dir.join("other_ca.pem");
    fs::write(&other_ca_path, to_pem("CERTIFICATE", other_ca.der())).unwrap();
    let _ = ca_cert;
    let issuer = Issuer::new(ca_params, ca_key);

    let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
    params.subject_alt_names = vec![SanType::IpAddress("127.0.0.1".parse().unwrap())];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let leaf_key = KeyPair::generate().unwrap();
    let leaf_cert = params.signed_by(&leaf_key, &issuer).unwrap();
    let leaf_der = leaf_cert.der().to_vec();
    let key_der = PrivateKeyDer::from_pem_slice(to_pem("PRIVATE KEY", &leaf_key.serialize_der()).as_bytes()).unwrap();
    let provider = Arc::new(aws_lc_rs::default_provider());
    let cfg = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(leaf_der.clone())], key_der)
        .unwrap();

    let srv = FakePg::start(FakePgConfig { ssl: SslBehavior::Accept { config: Arc::new(cfg), leaf_der }, ..Default::default() }).await;

    let (ok, step, code) = test_ssl(srv.addr.port(), SslMode::Require, other_ca_path.to_string_lossy().into_owned()).await;
    assert!(!ok);
    assert_eq!(step, Some(TestStep::Ssl));
    assert_eq!(code, Some(Code::DatabaseTLSFailed));
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn all_verifiers_refuse_mismatched_handshake_signature_on_tls12_and_tls13() {
    let dir = std::env::temp_dir().join(format!("fugue-db-mismatch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let (ca_cert, ca_params, ca_key) = make_ca("Mismatch Root CA");
    let ca_path = dir.join("ca.pem");
    fs::write(&ca_path, to_pem("CERTIFICATE", ca_cert.der())).unwrap();
    let ca_str = ca_path.to_string_lossy().into_owned();
    let issuer = Issuer::new(ca_params, ca_key);

    // Certificate A is valid for 127.0.0.1 under ca_cert; key B is a completely different keypair.
    let cert_a_der = make_leaf_der(&issuer, SanType::IpAddress("127.0.0.1".parse().unwrap()));
    let key_b = KeyPair::generate().unwrap();
    let key_b_der = PrivateKeyDer::from_pem_slice(to_pem("PRIVATE KEY", &key_b.serialize_der()).as_bytes()).unwrap();
    let signing_b = aws_lc_rs::sign::any_supported_type(&key_b_der).unwrap();
    let certified = Arc::new(CertifiedKey::new(vec![CertificateDer::from(cert_a_der.clone())], signing_b));

    for version in [ProtocolVersion::TLSv1_2, ProtocolVersion::TLSv1_3] {
        let proto = match version {
            ProtocolVersion::TLSv1_2 => &rustls::version::TLS12,
            _ => &rustls::version::TLS13,
        };
        let provider = Arc::new(aws_lc_rs::default_provider());
        let cfg = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[proto])
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(FixedCertResolver(Arc::clone(&certified))));
        let srv = FakePg::start(FakePgConfig {
            ssl: SslBehavior::Accept { config: Arc::new(cfg), leaf_der: cert_a_der.clone() },
            ..Default::default()
        })
        .await;

        for (mode, ca) in [(SslMode::Require, String::new()), (SslMode::VerifyCa, ca_str.clone()), (SslMode::VerifyFull, ca_str.clone())] {
            let (ok, step, code) = test_ssl(srv.addr.port(), mode, ca).await;
            assert!(!ok, "{version:?} {mode:?} unexpectedly accepted mismatched signature");
            assert_eq!(step, Some(TestStep::Ssl), "{version:?} {mode:?}");
            assert_eq!(code, Some(Code::DatabaseTLSFailed), "{version:?} {mode:?}");
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

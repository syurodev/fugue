//! TLS configuration builder for database connections (database.mdx §3).
//! Always TLS 1.2 minimum, `aws-lc-rs` crypto provider, explicit `WebPkiServerVerifier` over either
//! the configured CA file or the system trust store loaded fresh per test on a blocking thread.

pub(crate) mod cert_hash;
pub(crate) mod files;
pub(crate) mod key;

use std::path::Path;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::crypto::{aws_lc_rs, verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::sign::{CertifiedKey, SingleCertAndKey};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use zeroize::Zeroizing;

use crate::model::{Connection, SslMode};
use crate::tls::files::{expand_path, file_invalid, read_confined};

/// Returns a `rustls` TLS-failed error without passing foreign text through.
pub(crate) fn tls_failed(msg: &'static str) -> Error {
    Error::new(Code::DatabaseTLSFailed, msg)
}

/// Validates and constructs the explicit `ServerName` for the real database host (never 127.0.0.1).
pub(crate) fn server_name(host: &str) -> Result<ServerName<'static>, Error> {
    ServerName::try_from(host.to_owned()).map_err(|_| tls_failed("invalid tls server name"))
}

/// Builds a `ClientConfig` for `c`. Must be run on a blocking thread (reads files, decrypts keys, and loads native certs).
pub(crate) fn build_config_blocking(c: &Connection, home: &Path, key_password: &[u8]) -> Result<Arc<ClientConfig>, Error> {
    if c.ssl_mode == SslMode::Disable {
        return Err(Error::new(Code::InvalidArgument, "ssl mode disable takes no tls config"));
    }
    let provider = Arc::new(aws_lc_rs::default_provider());
    let verifier = build_verifier(c, home, &provider)?;
    let builder = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS12, &rustls::version::TLS13])
        .map_err(|_| tls_failed("failed to configure tls versions"))?
        .dangerous()
        .with_custom_certificate_verifier(verifier);

    let cfg = if c.settings.ssl_cert_path.is_empty() {
        builder.with_no_client_auth()
    } else {
        let certified = load_client_auth(c, home, key_password)?;
        builder.with_client_cert_resolver(Arc::new(SingleCertAndKey::from(certified)))
    };
    Ok(Arc::new(cfg))
}

fn build_verifier(c: &Connection, home: &Path, provider: &Arc<CryptoProvider>) -> Result<Arc<dyn ServerCertVerifier>, Error> {
    let has_ca = !c.settings.ssl_ca_path.is_empty();
    match c.ssl_mode {
        SslMode::Require if !has_ca => Ok(Arc::new(NoCertVerify { provider: Arc::clone(provider) })),
        SslMode::Require | SslMode::VerifyCa => {
            let roots = load_roots(c, home)?;
            let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::clone(provider))
                .build()
                .map_err(|_| tls_failed("failed to build tls verifier"))?;
            Ok(Arc::new(VerifyCaVerifier { inner }))
        }
        SslMode::VerifyFull => {
            let roots = load_roots(c, home)?;
            let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::clone(provider))
                .build()
                .map_err(|_| tls_failed("failed to build tls verifier"))?;
            Ok(inner)
        }
        SslMode::Disable => Err(tls_failed("ssl mode disable takes no verifier")),
    }
}

fn load_roots(c: &Connection, home: &Path) -> Result<RootCertStore, Error> {
    let mut store = RootCertStore::empty();
    if !c.settings.ssl_ca_path.is_empty() {
        let path = expand_path(&c.settings.ssl_ca_path, home)?;
        let pem = read_confined(&path)?;
        let mut added = 0usize;
        for cert in CertificateDer::pem_slice_iter(&pem) {
            let cert = cert.map_err(|_| file_invalid("the CA file holds an invalid certificate"))?;
            store.add(cert).map_err(|_| file_invalid("the CA file holds an invalid certificate"))?;
            added += 1;
        }
        if added == 0 {
            return Err(file_invalid("the CA file holds no certificate"));
        }
        return Ok(store);
    }
    let result = rustls_native_certs::load_native_certs();
    let mut added = 0usize;
    for cert in result.certs {
        if store.add(cert).is_ok() {
            added += 1;
        }
    }
    // Fail closed if no system root certificate could be loaded.
    if added == 0 {
        return Err(tls_failed("no system root certificates loaded"));
    }
    Ok(store)
}

/// Extracts only `CERTIFICATE` PEM blocks as raw bytes so non-UTF-8 preambles, trailing marker
/// whitespace, and combined cert+key files (including legacy encrypted keys with
/// `Proc-Type`/`DEK-Info` headers or OpenSSH keys) parse cleanly without passing key bytes through
/// `rustls-pki-types`.
fn parse_client_certs(cert_pem: &[u8]) -> Result<Vec<CertificateDer<'static>>, Error> {
    const BEGIN: &[u8] = b"-----BEGIN CERTIFICATE-----";
    const END: &[u8] = b"-----END CERTIFICATE-----";
    let mut chain = Vec::new();
    let mut current: Option<usize> = None;
    let mut offset = 0usize;
    for raw_line in cert_pem.split_inclusive(|&b| b == b'\n') {
        let line_start = offset;
        offset += raw_line.len();
        let line = key::trim_ascii_end(raw_line);
        if let Some(body_start) = current {
            if line == END {
                let body = &cert_pem[body_start..line_start];
                let mut clean = Zeroizing::new(Vec::with_capacity(BEGIN.len() + body.len() + END.len() + 4));
                clean.extend_from_slice(BEGIN);
                clean.push(b'\n');
                clean.extend_from_slice(body);
                if !body.ends_with(b"\n") {
                    clean.push(b'\n');
                }
                clean.extend_from_slice(END);
                clean.push(b'\n');
                let cert = CertificateDer::from_pem_slice(&clean).map_err(|_| file_invalid("the client certificate cannot be parsed"))?;
                chain.push(cert);
                current = None;
            }
        } else if line == BEGIN {
            current = Some(offset);
        }
    }
    if current.is_some() {
        return Err(file_invalid("the client certificate cannot be parsed"));
    }
    if chain.is_empty() {
        return Err(file_invalid("the client certificate file holds no certificate"));
    }
    Ok(chain)
}

fn load_client_auth(c: &Connection, home: &Path, key_password: &[u8]) -> Result<Arc<CertifiedKey>, Error> {
    let cert_path = expand_path(&c.settings.ssl_cert_path, home)?;
    let key_path = expand_path(&c.settings.ssl_key_path, home)?;
    let cert_pem = read_confined(&cert_path)?;
    let key_pem: Zeroizing<Vec<u8>> = read_confined(&key_path)?;
    let chain = parse_client_certs(&cert_pem)?;
    let loaded = key::load_client_key(&key_pem, key_password)?;
    let signing_key = aws_lc_rs::sign::any_supported_type(&loaded.der.as_der())
        .map_err(|_| file_invalid(if loaded.was_encrypted { key::ERR_KEY_DECRYPT_FAILED } else { key::ERR_KEY_UNPARSEABLE }))?;
    drop(loaded);
    let certified = CertifiedKey::new(chain, signing_key);
    certified.keys_match().map_err(|_| file_invalid("the client certificate and key do not form a pair"))?;
    Ok(Arc::new(certified))
}

/// Verifier for `ssl_mode = require` without a CA file: skips certificate chain/name checks,
/// while still verifying TLS 1.2/1.3 handshake signatures.
#[derive(Debug)]
struct NoCertVerify {
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for NoCertVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// Verifier for `verify-ca` (and `require` with a CA file): delegates to `WebPkiServerVerifier`
/// and accepts ONLY the two hostname-mismatch errors; every other error is refused.
#[derive(Debug)]
struct VerifyCaVerifier {
    inner: Arc<WebPkiServerVerifier>,
}

impl ServerCertVerifier for VerifyCaVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match self.inner.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now) {
            Ok(verified) => Ok(verified),
            Err(rustls::Error::InvalidCertificate(CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. })) => {
                Ok(ServerCertVerified::assertion())
            }
            Err(other) => Err(other),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

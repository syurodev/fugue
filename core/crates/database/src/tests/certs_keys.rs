//! Tests for password-protected TLS client keys (FUG-731): encrypted PKCS#8, legacy
//! `Proc-Type: 4,ENCRYPTED` PEM (AES-128/192/256-CBC for RSA and EC), OpenSSH format,
//! mismatched cert/key pairs, secret-free errors, and RFC 1321 MD5 vectors.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use aws_lc_rs::cipher::{EncryptionContext, PaddedBlockEncryptingKey, UnboundCipherKey, AES_128, AES_192, AES_256};
use aws_lc_rs::iv::FixedLength;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use fugue_platform::errcode::Code;
use rcgen::{CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair};
use russh::keys::ssh_key::LineEnding;
use russh::keys::{encode_pkcs8_pem_encrypted, PrivateKey};
use rustls::pki_types::PrivatePkcs8KeyDer;

use super::draft;
use crate::model::{Connection, SslMode};
use crate::tls::build_config_blocking;
use crate::tls::key::{
    evp_bytes_to_key_md5, ERR_KEY_DECRYPT_FAILED, ERR_KEY_PASSWORD_REQUIRED, ERR_KEY_UNPARSEABLE, ERR_KEY_UNSUPPORTED_CIPHER,
};

const KEY_PW: &[u8] = b"client-key-secret-pw-731";
const WRONG_PW: &[u8] = b"wrong-key-secret-pw-000";
static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

pub(super) struct TempCertDir(pub(super) PathBuf);

impl TempCertDir {
    pub(super) fn new(tag: &str) -> Self {
        let n = DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("fugue-db-keys-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub(super) fn write(&self, name: &str, content: &str) -> String {
        let p = self.0.join(name);
        fs::write(&p, content).unwrap();
        p.to_string_lossy().into_owned()
    }
}

impl Drop for TempCertDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn to_pem(label: &str, der: &[u8]) -> String {
    let encoded = B64.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in encoded.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

/// Encrypts raw PKCS#1 or SEC1 DER into legacy OpenSSL `Proc-Type: 4,ENCRYPTED` PEM.
pub(super) fn encrypt_legacy_pem(label: &str, cipher_name: &str, raw_der: &[u8], password: &[u8], iv: [u8; 16]) -> String {
    let (alg, key_len) = match cipher_name {
        "AES-128-CBC" => (&AES_128, 16),
        "AES-192-CBC" => (&AES_192, 24),
        "AES-256-CBC" => (&AES_256, 32),
        _ => panic!("unexpected cipher in test"),
    };
    let derived = evp_bytes_to_key_md5(password, &iv[..8], key_len);
    let unbound = UnboundCipherKey::new(alg, &derived).unwrap();
    let enc = PaddedBlockEncryptingKey::cbc_pkcs7(unbound).unwrap();
    let mut buf = raw_der.to_vec();
    let _ = enc.less_safe_encrypt(&mut buf, EncryptionContext::Iv128(FixedLength::from(iv))).unwrap();
    let iv_hex: String = iv.iter().map(|b| format!("{b:02X}")).collect();
    let mut out = format!("-----BEGIN {label}-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: {cipher_name},{iv_hex}\n\n");
    let encoded = B64.encode(&buf);
    for chunk in encoded.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn read_der_tlv(data: &[u8]) -> (u8, &[u8], &[u8]) {
    let tag = data[0];
    let (len, header_len) = if data[1] & 0x80 == 0 {
        (data[1] as usize, 2)
    } else {
        let count = (data[1] & 0x7f) as usize;
        let mut len = 0usize;
        for &b in &data[2..2 + count] {
            len = (len << 8) | b as usize;
        }
        (len, 2 + count)
    };
    (tag, &data[header_len..header_len + len], &data[header_len + len..])
}

/// Extracts the inner PKCS#1/SEC1 OCTET STRING payload from a PKCS#8 `PrivateKeyInfo` DER blob.
pub(super) fn unwrap_pkcs8_private_key(pkcs8_der: &[u8]) -> &[u8] {
    let (tag, seq, _) = read_der_tlv(pkcs8_der);
    assert_eq!(tag, 0x30);
    let (_ver_tag, _ver, rest) = read_der_tlv(seq);
    let (_alg_tag, _alg, rest) = read_der_tlv(rest);
    let (key_tag, key_bytes, _) = read_der_tlv(rest);
    assert_eq!(key_tag, 0x04);
    key_bytes
}

pub(super) fn make_ca_and_client(kp: &KeyPair) -> (rcgen::Certificate, rcgen::Certificate, String, String) {
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let mut ca_dn = DistinguishedName::new();
    ca_dn.push(DnType::CommonName, "Key Test CA");
    ca_params.distinguished_name = ca_dn;
    let ca_key = KeyPair::generate().unwrap();
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca_params, ca_key);

    let mut cli_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    let mut cli_dn = DistinguishedName::new();
    cli_dn.push(DnType::CommonName, "db-client");
    cli_params.distinguished_name = cli_dn;
    cli_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    let cli_cert = cli_params.signed_by(kp, &issuer).unwrap();
    let ca_pem = to_pem("CERTIFICATE", ca_cert.der());
    let cli_pem = to_pem("CERTIFICATE", cli_cert.der());
    (ca_cert, cli_cert, ca_pem, cli_pem)
}

pub(super) fn conn_with_paths(ca_path: String, cert_path: String, key_path: String) -> Connection {
    let mut d = draft("key-test");
    d.settings.host = "127.0.0.1".to_owned();
    d.port = 5432;
    d.ssl_mode = crate::SslChoice::Mode(SslMode::Require);
    d.settings.ssl_ca_path = ca_path;
    d.settings.ssl_cert_path = cert_path;
    d.settings.ssl_key_path = key_path;
    crate::validate::normalize(&d).unwrap()
}

fn generate_ecdsa_ssh_key() -> (PrivateKey, KeyPair) {
    let ssh_key =
        PrivateKey::random(&mut russh::keys::key::safe_rng(), russh::keys::Algorithm::Ecdsa { curve: russh::keys::EcdsaCurve::NistP256 })
            .unwrap();
    let pkcs8 = russh::keys::pkcs8::encode_pkcs8(&ssh_key).unwrap();
    let kp = KeyPair::from_pkcs8_der_and_sign_algo(&PrivatePkcs8KeyDer::from(pkcs8.as_slice()), &rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    (ssh_key, kp)
}

fn generate_rsa_ssh_key() -> (PrivateKey, KeyPair) {
    let pair = russh::keys::ssh_key::private::RsaKeypair::random(&mut russh::keys::key::safe_rng(), 2048).unwrap();
    let ssh_key = PrivateKey::new(russh::keys::ssh_key::private::KeypairData::Rsa(pair), "").unwrap();
    let pkcs8 = russh::keys::pkcs8::encode_pkcs8(&ssh_key).unwrap();
    let kp = KeyPair::from_pkcs8_der_and_sign_algo(&PrivatePkcs8KeyDer::from(pkcs8.as_slice()), &rcgen::PKCS_RSA_SHA256).unwrap();
    (ssh_key, kp)
}

fn assert_no_leak(err_msg: &str, password: &[u8], key_pem: &str) {
    let pw = std::str::from_utf8(password).unwrap_or("");
    if !pw.is_empty() {
        assert!(!err_msg.contains(pw), "error leaked password: {err_msg}");
    }
    assert!(!err_msg.contains("PRIVATE KEY"), "error leaked PEM header: {err_msg}");
    let body_sample: String =
        key_pem.lines().find(|l| !l.starts_with('-') && !l.contains(':') && l.len() >= 16).unwrap_or("").chars().take(16).collect();
    if !body_sample.is_empty() {
        assert!(!err_msg.contains(&body_sample), "error leaked key body: {err_msg}");
    }
}

fn check_matrix(dir: &TempCertDir, name: &str, ca_path: &str, cert_path: &str, key_pem: &str) {
    let key_path = dir.write(&format!("{name}.key"), key_pem);
    let c = conn_with_paths(ca_path.to_owned(), cert_path.to_owned(), key_path);

    let ok = build_config_blocking(&c, Path::new(""), KEY_PW);
    assert!(ok.is_ok(), "{name} with right password failed: {ok:?}");

    let missing = build_config_blocking(&c, Path::new(""), b"").unwrap_err();
    assert_eq!(missing.code(), Code::DatabaseFileInvalid, "{name} missing");
    assert_eq!(missing.message(), ERR_KEY_PASSWORD_REQUIRED, "{name} missing msg");
    assert_no_leak(missing.message(), KEY_PW, key_pem);

    let wrong = build_config_blocking(&c, Path::new(""), WRONG_PW).unwrap_err();
    assert_eq!(wrong.code(), Code::DatabaseFileInvalid, "{name} wrong");
    assert_eq!(wrong.message(), ERR_KEY_DECRYPT_FAILED, "{name} wrong msg");
    assert_no_leak(wrong.message(), WRONG_PW, key_pem);
}

#[test]
fn encrypted_pkcs8_legacy_pem_and_openssh_matrices() {
    let dir = TempCertDir::new("matrix");

    // 1. ECDSA P-256 keys: encrypted PKCS#8, legacy AES-256-CBC, OpenSSH (encrypted + plain).
    let (ec_ssh, ec_kp) = generate_ecdsa_ssh_key();
    let (_, _, ca_pem, ec_cert_pem) = make_ca_and_client(&ec_kp);
    let ca_path = dir.write("ca.pem", &ca_pem);
    let ec_cert_path = dir.write("ec.crt", &ec_cert_pem);

    let mut ec_pkcs8_enc = Vec::new();
    encode_pkcs8_pem_encrypted(&ec_ssh, KEY_PW, 1000, &mut ec_pkcs8_enc).unwrap();
    check_matrix(&dir, "ec_pkcs8", &ca_path, &ec_cert_path, &String::from_utf8(ec_pkcs8_enc).unwrap());

    let ec_pkcs8_der = russh::keys::pkcs8::encode_pkcs8(&ec_ssh).unwrap();
    let ec_sec1_der = unwrap_pkcs8_private_key(&ec_pkcs8_der);
    for cipher in ["AES-128-CBC", "AES-192-CBC", "AES-256-CBC"] {
        let pem = encrypt_legacy_pem("EC PRIVATE KEY", cipher, ec_sec1_der, KEY_PW, [0x42; 16]);
        check_matrix(&dir, &format!("ec_legacy_{cipher}"), &ca_path, &ec_cert_path, &pem);
    }

    let ec_openssh_enc = ec_ssh.encrypt(&mut russh::keys::key::safe_rng(), std::str::from_utf8(KEY_PW).unwrap()).unwrap();
    check_matrix(&dir, "ec_openssh", &ca_path, &ec_cert_path, &ec_openssh_enc.to_openssh(LineEnding::LF).unwrap());

    let ec_openssh_plain = ec_ssh.to_openssh(LineEnding::LF).unwrap();
    let plain_path = dir.write("ec_openssh_plain.key", &ec_openssh_plain);
    let plain_conn = conn_with_paths(ca_path.clone(), ec_cert_path, plain_path);
    assert!(build_config_blocking(&plain_conn, Path::new(""), b"").is_ok());
    assert!(build_config_blocking(&plain_conn, Path::new(""), KEY_PW).is_ok());

    // 2. RSA-2048 keys: encrypted PKCS#8, legacy AES-128-CBC & AES-256-CBC, OpenSSH.
    let (rsa_ssh, rsa_kp) = generate_rsa_ssh_key();
    let (_, _, _, rsa_cert_pem) = make_ca_and_client(&rsa_kp);
    let rsa_cert_path = dir.write("rsa.crt", &rsa_cert_pem);

    let mut rsa_pkcs8_enc = Vec::new();
    encode_pkcs8_pem_encrypted(&rsa_ssh, KEY_PW, 1000, &mut rsa_pkcs8_enc).unwrap();
    check_matrix(&dir, "rsa_pkcs8", &ca_path, &rsa_cert_path, &String::from_utf8(rsa_pkcs8_enc).unwrap());

    let rsa_pkcs8_der = russh::keys::pkcs8::encode_pkcs8(&rsa_ssh).unwrap();
    let rsa_pkcs1_der = unwrap_pkcs8_private_key(&rsa_pkcs8_der);
    for cipher in ["AES-128-CBC", "AES-256-CBC"] {
        let pem = encrypt_legacy_pem("RSA PRIVATE KEY", cipher, rsa_pkcs1_der, KEY_PW, [0x7f; 16]);
        check_matrix(&dir, &format!("rsa_legacy_{cipher}"), &ca_path, &rsa_cert_path, &pem);
    }

    let rsa_openssh_enc = rsa_ssh.encrypt(&mut russh::keys::key::safe_rng(), std::str::from_utf8(KEY_PW).unwrap()).unwrap();
    check_matrix(&dir, "rsa_openssh", &ca_path, &rsa_cert_path, &rsa_openssh_enc.to_openssh(LineEnding::LF).unwrap());

    // 3. Unsupported legacy cipher (DES-EDE3-CBC) is refused cleanly.
    let des_pem = "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: DES-EDE3-CBC,0102030405060708\n\nAAAA\n-----END RSA PRIVATE KEY-----\n";
    let des_path = dir.write("rsa_des.key", des_pem);
    let des_conn = conn_with_paths(ca_path.clone(), rsa_cert_path.clone(), des_path);
    let des_err = build_config_blocking(&des_conn, Path::new(""), KEY_PW).unwrap_err();
    assert_eq!(des_err.code(), Code::DatabaseFileInvalid);
    assert_eq!(des_err.message(), ERR_KEY_UNSUPPORTED_CIPHER);
    assert_no_leak(des_err.message(), KEY_PW, des_pem);

    // 4. Mismatched cert and encrypted key are refused cleanly.
    let mismatch_key_path = dir.write("mismatch.key", &ec_openssh_enc.to_openssh(LineEnding::LF).unwrap());
    let mismatch_conn = conn_with_paths(ca_path, rsa_cert_path, mismatch_key_path);
    let mismatch_err = build_config_blocking(&mismatch_conn, Path::new(""), KEY_PW).unwrap_err();
    assert_eq!(mismatch_err.code(), Code::DatabaseFileInvalid);
    assert_eq!(mismatch_err.message(), "the client certificate and key do not form a pair");
    assert_no_leak(mismatch_err.message(), KEY_PW, &ec_openssh_enc.to_openssh(LineEnding::LF).unwrap());
}

#[test]
fn multi_block_pem_skips_non_key_blocks_and_uses_first_private_key() {
    let dir = TempCertDir::new("multiblock");
    let (ec_ssh, ec_kp) = generate_ecdsa_ssh_key();
    let (_, rsa_kp) = generate_rsa_ssh_key();
    let (_, _, ca_pem, ec_cert_pem) = make_ca_and_client(&ec_kp);
    let ca_path = dir.write("ca.pem", &ca_pem);
    let ec_cert_path = dir.write("ec.crt", &ec_cert_pem);

    let ec_params_block = "-----BEGIN EC PARAMETERS-----\nBggqhkjOPQMBBw==\n-----END EC PARAMETERS-----\n";
    let ec_pkcs8_der = russh::keys::pkcs8::encode_pkcs8(&ec_ssh).unwrap();
    let ec_sec1_der = unwrap_pkcs8_private_key(&ec_pkcs8_der);
    let ec_plain_sec1 = to_pem("EC PRIVATE KEY", ec_sec1_der);
    let ec_legacy_enc = encrypt_legacy_pem("EC PRIVATE KEY", "AES-256-CBC", ec_sec1_der, KEY_PW, [0x13; 16]);
    let mut ec_pkcs8_enc_bytes = Vec::new();
    encode_pkcs8_pem_encrypted(&ec_ssh, KEY_PW, 1000, &mut ec_pkcs8_enc_bytes).unwrap();
    let ec_pkcs8_enc = String::from_utf8(ec_pkcs8_enc_bytes).unwrap();
    let ec_openssh_enc = ec_ssh.encrypt(&mut russh::keys::key::safe_rng(), std::str::from_utf8(KEY_PW).unwrap()).unwrap();
    let ec_openssh_pem = ec_openssh_enc.to_openssh(LineEnding::LF).unwrap();

    // 1. EC PARAMETERS followed by unencrypted and legacy encrypted EC PRIVATE KEY.
    let p_unenc = dir.write("ecparam_plain.key", &format!("{ec_params_block}{ec_plain_sec1}"));
    assert!(build_config_blocking(&conn_with_paths(ca_path.clone(), ec_cert_path.clone(), p_unenc), Path::new(""), b"").is_ok());
    let p_enc = dir.write("ecparam_enc.key", &format!("{ec_params_block}{ec_legacy_enc}"));
    assert!(build_config_blocking(&conn_with_paths(ca_path.clone(), ec_cert_path.clone(), p_enc), Path::new(""), KEY_PW).is_ok());

    // 2. Single PEM holding CERTIFICATE then key, used for both ssl_cert_path and ssl_key_path.
    for (name, key_block, pw) in [
        ("combined_plain", ec_plain_sec1.as_str(), b"".as_slice()),
        ("combined_pkcs8", ec_pkcs8_enc.as_str(), KEY_PW),
        ("combined_legacy", ec_legacy_enc.as_str(), KEY_PW),
        ("combined_openssh", ec_openssh_pem.as_str(), KEY_PW),
    ] {
        let combined = dir.write(&format!("{name}.pem"), &format!("{ec_cert_pem}{key_block}"));
        let c = conn_with_paths(ca_path.clone(), combined.clone(), combined);
        assert!(build_config_blocking(&c, Path::new(""), pw).is_ok(), "{name} failed");
        if !pw.is_empty() {
            let err = build_config_blocking(&c, Path::new(""), WRONG_PW).unwrap_err();
            assert_eq!(err.code(), Code::DatabaseFileInvalid);
            assert!(err.message().contains("wrong password") && err.message().contains("AES with SHA-256"), "{}", err.message());
            assert_no_leak(err.message(), WRONG_PW, key_block);
        }
    }

    // 3. File with no private key block -> "the client key cannot be parsed".
    for (name, body) in [("cert_only", ec_cert_pem.as_str()), ("ecparam_only", ec_params_block)] {
        let path = dir.write(&format!("{name}.pem"), body);
        let err = build_config_blocking(&conn_with_paths(ca_path.clone(), ec_cert_path.clone(), path), Path::new(""), b"").unwrap_err();
        assert_eq!((err.code(), err.message()), (Code::DatabaseFileInvalid, ERR_KEY_UNPARSEABLE), "{name}");
    }

    // 4. First private key block wins: mismatched key before matching key fails pairing.
    let rsa_plain_pem = to_pem("PRIVATE KEY", &rsa_kp.serialize_der());
    let two_keys = dir.write("two_keys.pem", &format!("{rsa_plain_pem}{ec_plain_sec1}"));
    let err = build_config_blocking(&conn_with_paths(ca_path, ec_cert_path, two_keys), Path::new(""), b"").unwrap_err();
    assert_eq!((err.code(), err.message()), (Code::DatabaseFileInvalid, "the client certificate and key do not form a pair"));
}

#[test]
fn decrypt_error_names_both_causes_and_missing_password_stays_distinct() {
    assert!(ERR_KEY_DECRYPT_FAILED.contains("wrong password"));
    assert!(ERR_KEY_DECRYPT_FAILED.contains("AES with SHA-256"));
    assert_eq!(ERR_KEY_PASSWORD_REQUIRED, "the client key needs its password");
}

fn trail_ws(pem: &str) -> String {
    pem.lines().map(|l| if l.starts_with("-----") { format!("{l}  \t\n") } else { format!("{l}\n") }).collect()
}

fn write_bytes(dir: &TempCertDir, name: &str, bytes: &[u8]) -> String {
    let p = dir.0.join(name);
    fs::write(&p, bytes).unwrap();
    p.to_string_lossy().into_owned()
}

#[test]
fn pem_scanner_accepts_trailing_whitespace_and_non_utf8_preamble_and_refuses_leading_junk() {
    let dir = TempCertDir::new("scanner");
    let (ec_ssh, ec_kp) = generate_ecdsa_ssh_key();
    let (_, _, ca_pem, ec_cert_pem) = make_ca_and_client(&ec_kp);
    let ca_path = dir.write("ca.pem", &ca_pem);
    let ec_pkcs8_der = russh::keys::pkcs8::encode_pkcs8(&ec_ssh).unwrap();
    let ec_plain_pkcs8 = to_pem("PRIVATE KEY", &ec_pkcs8_der);
    let ec_sec1_der = unwrap_pkcs8_private_key(&ec_pkcs8_der);
    let ec_legacy_enc = encrypt_legacy_pem("EC PRIVATE KEY", "AES-256-CBC", ec_sec1_der, KEY_PW, [0x21; 16]);

    // 1. Trailing spaces/tabs on BEGIN/END markers (plain cert, plain PKCS#8 key, legacy encrypted key).
    let cert_ws = dir.write("cert_ws.crt", &trail_ws(&ec_cert_pem));
    let key_ws = dir.write("key_ws.key", &trail_ws(&ec_plain_pkcs8));
    assert!(build_config_blocking(&conn_with_paths(ca_path.clone(), cert_ws.clone(), key_ws), Path::new(""), b"").is_ok());
    let legacy_ws = dir.write("legacy_ws.key", &trail_ws(&ec_legacy_enc));
    assert!(build_config_blocking(&conn_with_paths(ca_path.clone(), cert_ws, legacy_ws), Path::new(""), KEY_PW).is_ok());

    // 2. Non-UTF-8 (Latin-1) preamble before cert and key blocks.
    let mut cert_latin1 = b"subject: caf\xe9\n".to_vec();
    cert_latin1.extend_from_slice(ec_cert_pem.as_bytes());
    let mut key_latin1 = b"subject: caf\xe9\n".to_vec();
    key_latin1.extend_from_slice(ec_plain_pkcs8.as_bytes());
    let c_lat = write_bytes(&dir, "cert_lat.crt", &cert_latin1);
    let k_lat = write_bytes(&dir, "key_lat.key", &key_latin1);
    assert!(build_config_blocking(&conn_with_paths(ca_path.clone(), c_lat, k_lat), Path::new(""), b"").is_ok());

    // 3. CRLF files work.
    let cert_crlf = dir.write("cert_crlf.crt", &ec_cert_pem.replace('\n', "\r\n"));
    let key_crlf = dir.write("key_crlf.key", &ec_plain_pkcs8.replace('\n', "\r\n"));
    assert!(build_config_blocking(&conn_with_paths(ca_path.clone(), cert_crlf.clone(), key_crlf.clone()), Path::new(""), b"").is_ok());

    // 4. Leading spaces or UTF-8 BOM before BEGIN marker remain refused.
    for (name, prefix) in [("lead_space", b" ".as_slice()), ("bom", b"\xEF\xBB\xBF".as_slice())] {
        let mut bad_cert = prefix.to_vec();
        bad_cert.extend_from_slice(ec_cert_pem.as_bytes());
        let bc = write_bytes(&dir, &format!("{name}.crt"), &bad_cert);
        assert_eq!(
            build_config_blocking(&conn_with_paths(ca_path.clone(), bc, key_crlf.clone()), Path::new(""), b"").unwrap_err().code(),
            Code::DatabaseFileInvalid
        );
        let mut bad_key = prefix.to_vec();
        bad_key.extend_from_slice(ec_plain_pkcs8.as_bytes());
        let bk = write_bytes(&dir, &format!("{name}.key"), &bad_key);
        assert_eq!(
            build_config_blocking(&conn_with_paths(ca_path.clone(), cert_crlf.clone(), bk), Path::new(""), b"").unwrap_err().code(),
            Code::DatabaseFileInvalid
        );
    }

    // 5. CERTIFICATE block with no END line -> "the client certificate cannot be parsed".
    let unclosed = ec_cert_pem.lines().take_while(|l| !l.starts_with("-----END ")).collect::<Vec<_>>().join("\n");
    let unclosed_path = dir.write("unclosed.crt", &unclosed);
    let err = build_config_blocking(&conn_with_paths(ca_path, unclosed_path, key_crlf), Path::new(""), b"").unwrap_err();
    assert_eq!((err.code(), err.message()), (Code::DatabaseFileInvalid, "the client certificate cannot be parsed"));
}

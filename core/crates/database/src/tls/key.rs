//! Client private key loading and decryption with zeroized output buffers.
//! Supports encrypted PKCS#8 (`ENCRYPTED PRIVATE KEY`), legacy OpenSSL PEM
//! (`Proc-Type: 4,ENCRYPTED` with AES-128/192/256-CBC), OpenSSH private keys, and unencrypted
//! PKCS#8/PKCS#1/SEC1 PEM. Non-private-key blocks (such as `EC PARAMETERS` or `CERTIFICATE`) are
//! skipped so the first supported private key block wins. Errors are fixed messages and never
//! include key or password bytes.

use aws_lc_rs::cipher::{DecryptionContext, PaddedBlockDecryptingKey, UnboundCipherKey, AES_128, AES_192, AES_256};
use aws_lc_rs::iv::FixedLength;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use fugue_platform::errcode::Error;
use md5::{Digest, Md5};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs1KeyDer, PrivatePkcs8KeyDer, PrivateSec1KeyDer};
use zeroize::{Zeroize, Zeroizing};

use crate::tls::files::file_invalid;

pub(crate) const ERR_KEY_PASSWORD_REQUIRED: &str = "the client key needs its password";
pub(crate) const ERR_KEY_DECRYPT_FAILED: &str =
    "the client key could not be decrypted (wrong password, or an unsupported encryption scheme; use AES with SHA-256)";
pub(crate) const ERR_KEY_UNSUPPORTED_CIPHER: &str = "the client key uses an unsupported encryption cipher";
pub(crate) const ERR_KEY_UNPARSEABLE: &str = "the client key cannot be parsed";
pub(crate) const ERR_KEY_TYPE_UNSUPPORTED: &str = "the client key type is not supported";

const BEGIN_PKCS8_ENC: &str = "-----BEGIN ENCRYPTED PRIVATE KEY-----";
const BEGIN_OPENSSH: &str = "-----BEGIN OPENSSH PRIVATE KEY-----";
const BEGIN_PKCS8: &str = "-----BEGIN PRIVATE KEY-----";
const BEGIN_RSA: &str = "-----BEGIN RSA PRIVATE KEY-----";
const BEGIN_EC: &str = "-----BEGIN EC PRIVATE KEY-----";

/// Decrypted private key DER kept in `Zeroizing` storage until explicitly dropped.
pub(crate) enum DecryptedKey {
    Pkcs8(Zeroizing<Vec<u8>>),
    Pkcs1(Zeroizing<Vec<u8>>),
    Sec1(Zeroizing<Vec<u8>>),
}

impl DecryptedKey {
    pub(crate) fn as_der(&self) -> PrivateKeyDer<'_> {
        match self {
            Self::Pkcs8(bytes) => PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(bytes.as_slice())),
            Self::Pkcs1(bytes) => PrivateKeyDer::Pkcs1(PrivatePkcs1KeyDer::from(bytes.as_slice())),
            Self::Sec1(bytes) => PrivateKeyDer::Sec1(PrivateSec1KeyDer::from(bytes.as_slice())),
        }
    }
}

pub(crate) struct LoadedKey {
    pub(crate) der: DecryptedKey,
    pub(crate) was_encrypted: bool,
}

struct KeyBlockKind {
    begin: &'static [u8],
    end: &'static [u8],
    begin_str: &'static str,
    end_str: &'static str,
}

const KEY_BLOCK_KINDS: [KeyBlockKind; 5] = [
    KeyBlockKind {
        begin: BEGIN_PKCS8_ENC.as_bytes(),
        end: b"-----END ENCRYPTED PRIVATE KEY-----",
        begin_str: BEGIN_PKCS8_ENC,
        end_str: "-----END ENCRYPTED PRIVATE KEY-----",
    },
    KeyBlockKind {
        begin: BEGIN_OPENSSH.as_bytes(),
        end: b"-----END OPENSSH PRIVATE KEY-----",
        begin_str: BEGIN_OPENSSH,
        end_str: "-----END OPENSSH PRIVATE KEY-----",
    },
    KeyBlockKind {
        begin: BEGIN_PKCS8.as_bytes(),
        end: b"-----END PRIVATE KEY-----",
        begin_str: BEGIN_PKCS8,
        end_str: "-----END PRIVATE KEY-----",
    },
    KeyBlockKind {
        begin: BEGIN_RSA.as_bytes(),
        end: b"-----END RSA PRIVATE KEY-----",
        begin_str: BEGIN_RSA,
        end_str: "-----END RSA PRIVATE KEY-----",
    },
    KeyBlockKind {
        begin: BEGIN_EC.as_bytes(),
        end: b"-----END EC PRIVATE KEY-----",
        begin_str: BEGIN_EC,
        end_str: "-----END EC PRIVATE KEY-----",
    },
];

/// Strips trailing ASCII whitespace only, leaving leading spaces and UTF-8 BOM intact.
pub(crate) fn trim_ascii_end(mut line: &[u8]) -> &[u8] {
    while let Some((&last, rest)) = line.split_last() {
        if last.is_ascii_whitespace() {
            line = rest;
        } else {
            break;
        }
    }
    line
}

/// Scans raw bytes for the first supported private key PEM block, skipping preceding blocks and
/// non-UTF-8 text outside the matched block. Returns the block kind and its inner body bytes.
fn find_private_key_block(pem: &[u8]) -> Option<(&'static KeyBlockKind, &[u8])> {
    let mut offset = 0usize;
    let mut current: Option<(&'static KeyBlockKind, usize)> = None;
    for raw_line in pem.split_inclusive(|&b| b == b'\n') {
        let line_start = offset;
        offset += raw_line.len();
        let line = trim_ascii_end(raw_line);
        if let Some((kind, body_start)) = current {
            if line == kind.end {
                return Some((kind, &pem[body_start..line_start]));
            }
        } else if let Some(kind) = KEY_BLOCK_KINDS.iter().find(|k| k.begin == line) {
            current = Some((kind, offset));
        }
    }
    None
}

fn wrap_clean_block(kind: &KeyBlockKind, body: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(kind.begin.len() + body.len() + kind.end.len() + 4));
    out.extend_from_slice(kind.begin);
    out.push(b'\n');
    out.extend_from_slice(body);
    if !body.ends_with(b"\n") {
        out.push(b'\n');
    }
    out.extend_from_slice(kind.end);
    out.push(b'\n');
    out
}

/// Parses and optionally decrypts the first supported private key PEM block. Run on a blocking
/// thread.
pub(crate) fn load_client_key(key_pem: &[u8], key_password: &[u8]) -> Result<LoadedKey, Error> {
    let (kind, body_bytes) = find_private_key_block(key_pem).ok_or_else(|| file_invalid(ERR_KEY_UNPARSEABLE))?;
    let body_str = std::str::from_utf8(body_bytes).map_err(|_| file_invalid(ERR_KEY_UNPARSEABLE))?;

    match kind.begin_str {
        BEGIN_PKCS8_ENC => load_encrypted_pkcs8(body_str, key_password),
        BEGIN_OPENSSH => {
            let mut clean = Zeroizing::new(String::with_capacity(kind.begin_str.len() + body_str.len() + kind.end_str.len() + 4));
            clean.push_str(kind.begin_str);
            clean.push('\n');
            clean.push_str(body_str);
            if !body_str.ends_with('\n') {
                clean.push('\n');
            }
            clean.push_str(kind.end_str);
            clean.push('\n');
            load_openssh(&clean, key_password)
        }
        BEGIN_RSA | BEGIN_EC => {
            let (headers, body) = split_pem_block(body_str)?;
            let is_encrypted = headers.iter().any(|l| l.starts_with("Proc-Type:") && l.contains("ENCRYPTED"));
            if is_encrypted {
                load_legacy_encrypted(kind.begin_str, &headers, &body, key_password)
            } else {
                let clean = wrap_clean_block(kind, body_bytes);
                load_unencrypted(&clean)
            }
        }
        BEGIN_PKCS8 => {
            let clean = wrap_clean_block(kind, body_bytes);
            load_unencrypted(&clean)
        }
        _ => Err(file_invalid(ERR_KEY_UNPARSEABLE)),
    }
}

fn split_pem_block(body_str: &str) -> Result<(Vec<&str>, String), Error> {
    let mut headers = Vec::new();
    let mut body = String::new();
    let mut in_headers = true;
    for line in body_str.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            in_headers = false;
            continue;
        }
        if in_headers && trimmed.contains(':') {
            headers.push(trimmed);
        } else {
            in_headers = false;
            body.push_str(trimmed);
        }
    }
    if body.is_empty() {
        return Err(file_invalid(ERR_KEY_UNPARSEABLE));
    }
    Ok((headers, body))
}

fn decode_b64_zeroizing(body: &str) -> Result<Zeroizing<Vec<u8>>, Error> {
    let mut clean = Zeroizing::new(String::with_capacity(body.len()));
    for ch in body.chars() {
        if !ch.is_ascii_whitespace() {
            clean.push(ch);
        }
    }
    let decoded = B64.decode(clean.as_bytes()).map_err(|_| file_invalid(ERR_KEY_UNPARSEABLE))?;
    Ok(Zeroizing::new(decoded))
}

fn load_encrypted_pkcs8(body_str: &str, key_password: &[u8]) -> Result<LoadedKey, Error> {
    if key_password.is_empty() {
        return Err(file_invalid(ERR_KEY_PASSWORD_REQUIRED));
    }
    let (_, body) = split_pem_block(body_str)?;
    let der = decode_b64_zeroizing(&body)?;
    let key = russh::keys::pkcs8::decode_pkcs8(&der, Some(key_password)).map_err(|_| file_invalid(ERR_KEY_DECRYPT_FAILED))?;
    let pkcs8 = Zeroizing::new(russh::keys::pkcs8::encode_pkcs8(&key).map_err(|_| file_invalid(ERR_KEY_TYPE_UNSUPPORTED))?);
    Ok(LoadedKey { der: DecryptedKey::Pkcs8(pkcs8), was_encrypted: true })
}

fn load_openssh(text: &str, key_password: &[u8]) -> Result<LoadedKey, Error> {
    let (key, was_encrypted) = match russh::keys::decode_secret_key(text, None) {
        Ok(key) => (key, false),
        Err(russh::keys::Error::KeyIsEncrypted) => {
            if key_password.is_empty() {
                return Err(file_invalid(ERR_KEY_PASSWORD_REQUIRED));
            }
            let pass = std::str::from_utf8(key_password).map_err(|_| file_invalid(ERR_KEY_DECRYPT_FAILED))?;
            let key = russh::keys::decode_secret_key(text, Some(pass)).map_err(|_| file_invalid(ERR_KEY_DECRYPT_FAILED))?;
            (key, true)
        }
        Err(_) => return Err(file_invalid(ERR_KEY_UNPARSEABLE)),
    };
    let pkcs8 = Zeroizing::new(russh::keys::pkcs8::encode_pkcs8(&key).map_err(|_| file_invalid(ERR_KEY_TYPE_UNSUPPORTED))?);
    Ok(LoadedKey { der: DecryptedKey::Pkcs8(pkcs8), was_encrypted })
}

fn load_unencrypted(key_pem: &[u8]) -> Result<LoadedKey, Error> {
    let mut raw = PrivateKeyDer::from_pem_slice(key_pem).map_err(|_| file_invalid(ERR_KEY_UNPARSEABLE))?;
    let bytes = Zeroizing::new(raw.secret_der().to_vec());
    let der = match &raw {
        PrivateKeyDer::Pkcs8(_) => DecryptedKey::Pkcs8(bytes),
        PrivateKeyDer::Pkcs1(_) => DecryptedKey::Pkcs1(bytes),
        PrivateKeyDer::Sec1(_) => DecryptedKey::Sec1(bytes),
        _ => {
            raw.zeroize();
            return Err(file_invalid(ERR_KEY_TYPE_UNSUPPORTED));
        }
    };
    raw.zeroize();
    Ok(LoadedKey { der, was_encrypted: false })
}

fn decode_hex_iv(hex: &str) -> Result<[u8; 16], Error> {
    let bytes = hex.as_bytes();
    if bytes.len() != 32 {
        return Err(file_invalid(ERR_KEY_UNPARSEABLE));
    }
    let mut iv = [0u8; 16];
    for (i, slot) in iv.iter_mut().enumerate() {
        let hi = hex_nibble(bytes[i * 2]).ok_or_else(|| file_invalid(ERR_KEY_UNPARSEABLE))?;
        let lo = hex_nibble(bytes[i * 2 + 1]).ok_or_else(|| file_invalid(ERR_KEY_UNPARSEABLE))?;
        *slot = (hi << 4) | lo;
    }
    Ok(iv)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn load_legacy_encrypted(header: &str, headers: &[&str], body: &str, key_password: &[u8]) -> Result<LoadedKey, Error> {
    if key_password.is_empty() {
        return Err(file_invalid(ERR_KEY_PASSWORD_REQUIRED));
    }
    let dek = headers.iter().find_map(|l| l.strip_prefix("DEK-Info:")).ok_or_else(|| file_invalid(ERR_KEY_UNPARSEABLE))?;
    let (cipher_name, iv_hex) = dek.split_once(',').ok_or_else(|| file_invalid(ERR_KEY_UNPARSEABLE))?;
    let (alg, key_len) = match cipher_name.trim() {
        "AES-128-CBC" => (&AES_128, 16),
        "AES-192-CBC" => (&AES_192, 24),
        "AES-256-CBC" => (&AES_256, 32),
        _ => return Err(file_invalid(ERR_KEY_UNSUPPORTED_CIPHER)),
    };
    let iv = decode_hex_iv(iv_hex.trim())?;
    let mut buf = decode_b64_zeroizing(body)?;
    if buf.is_empty() || !buf.len().is_multiple_of(16) {
        return Err(file_invalid(ERR_KEY_DECRYPT_FAILED));
    }

    let derived = evp_bytes_to_key_md5(key_password, &iv[..8], key_len);
    let unbound = UnboundCipherKey::new(alg, &derived).map_err(|_| file_invalid(ERR_KEY_DECRYPT_FAILED))?;
    let cipher = PaddedBlockDecryptingKey::cbc_pkcs7(unbound).map_err(|_| file_invalid(ERR_KEY_DECRYPT_FAILED))?;
    let plain_len = cipher
        .decrypt(buf.as_mut_slice(), DecryptionContext::Iv128(FixedLength::from(iv)))
        .map_err(|_| file_invalid(ERR_KEY_DECRYPT_FAILED))?
        .len();
    buf.truncate(plain_len);

    let der = if header == BEGIN_RSA { DecryptedKey::Pkcs1(buf) } else { DecryptedKey::Sec1(buf) };
    Ok(LoadedKey { der, was_encrypted: true })
}

/// OpenSSL `EVP_BytesToKey` with MD5 and iteration count 1, used by legacy `Proc-Type: 4,ENCRYPTED` PEM.
pub(crate) fn evp_bytes_to_key_md5(password: &[u8], salt: &[u8], key_len: usize) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(key_len + 16));
    let mut prev: Option<Zeroizing<[u8; 16]>> = None;
    while out.len() < key_len {
        let mut hasher = Md5::new();
        if let Some(ref p) = prev {
            hasher.update(p.as_slice());
        }
        hasher.update(password);
        hasher.update(salt);
        let digest: Zeroizing<[u8; 16]> = Zeroizing::new(hasher.finalize().into());
        out.extend_from_slice(digest.as_slice());
        prev = Some(digest);
    }
    out.truncate(key_len);
    out
}

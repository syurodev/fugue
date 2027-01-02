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

fn is_supported_private_key_header(line: &str) -> bool {
    matches!(line, BEGIN_PKCS8_ENC | BEGIN_OPENSSH | BEGIN_PKCS8 | BEGIN_RSA | BEGIN_EC)
}

fn end_matches_begin(begin_line: &str, end_line: &str) -> bool {
    let begin_label = begin_line.strip_prefix("-----BEGIN ").and_then(|s| s.strip_suffix("-----"));
    let end_label = end_line.strip_prefix("-----END ").and_then(|s| s.strip_suffix("-----"));
    begin_label.is_some() && begin_label == end_label
}

/// Scans `text` for the first supported private key PEM block, skipping preceding blocks such as
/// `EC PARAMETERS` or `CERTIFICATE`.
fn find_private_key_block(text: &str) -> Option<(&str, &str)> {
    let mut offset = 0usize;
    let mut current: Option<(&str, usize)> = None;
    for raw_line in text.split_inclusive('\n') {
        let line_start = offset;
        offset += raw_line.len();
        let line = raw_line.trim_end_matches(['\r', '\n']);
        if let Some((header, block_start)) = current {
            if end_matches_begin(header, line) {
                return Some((header, &text[block_start..offset]));
            }
        } else if is_supported_private_key_header(line) {
            current = Some((line, line_start));
        }
    }
    None
}

/// Parses and optionally decrypts the first supported private key PEM block. Run on a blocking
/// thread.
pub(crate) fn load_client_key(key_pem: &[u8], key_password: &[u8]) -> Result<LoadedKey, Error> {
    let text = std::str::from_utf8(key_pem).map_err(|_| file_invalid(ERR_KEY_UNPARSEABLE))?;
    let (header, block_text) = find_private_key_block(text).ok_or_else(|| file_invalid(ERR_KEY_UNPARSEABLE))?;
    let inner_lines = block_text.lines().map(|l| l.trim_end_matches('\r')).skip(1);

    match header {
        BEGIN_PKCS8_ENC => load_encrypted_pkcs8(inner_lines, key_password),
        BEGIN_OPENSSH => load_openssh(block_text, key_password),
        BEGIN_RSA | BEGIN_EC => {
            let (headers, body) = split_pem_block(inner_lines)?;
            let is_encrypted = headers.iter().any(|l| l.starts_with("Proc-Type:") && l.contains("ENCRYPTED"));
            if is_encrypted {
                load_legacy_encrypted(header, &headers, &body, key_password)
            } else {
                load_unencrypted(block_text.as_bytes())
            }
        }
        BEGIN_PKCS8 => load_unencrypted(block_text.as_bytes()),
        _ => Err(file_invalid(ERR_KEY_UNPARSEABLE)),
    }
}

fn split_pem_block<'a>(lines: impl Iterator<Item = &'a str>) -> Result<(Vec<&'a str>, String), Error> {
    let mut headers = Vec::new();
    let mut body = String::new();
    let mut in_headers = true;
    let mut saw_end = false;
    for line in lines {
        if line.starts_with("-----END ") {
            saw_end = true;
            break;
        }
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
    if !saw_end || body.is_empty() {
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

fn load_encrypted_pkcs8<'a>(lines: impl Iterator<Item = &'a str>, key_password: &[u8]) -> Result<LoadedKey, Error> {
    if key_password.is_empty() {
        return Err(file_invalid(ERR_KEY_PASSWORD_REQUIRED));
    }
    let (_, body) = split_pem_block(lines)?;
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

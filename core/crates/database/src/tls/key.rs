//! Client private key loading and decryption with zeroized output buffers.
//! Supports encrypted PKCS#8 (`ENCRYPTED PRIVATE KEY`), legacy OpenSSL PEM
//! (`Proc-Type: 4,ENCRYPTED` with AES-128/192/256-CBC), OpenSSH private keys, and unencrypted
//! PKCS#8/PKCS#1/SEC1 PEM. Errors are fixed messages and never include key or password bytes.

use aws_lc_rs::cipher::{DecryptionContext, PaddedBlockDecryptingKey, UnboundCipherKey, AES_128, AES_192, AES_256};
use aws_lc_rs::iv::FixedLength;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use fugue_platform::errcode::Error;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs1KeyDer, PrivatePkcs8KeyDer, PrivateSec1KeyDer};
use zeroize::{Zeroize, Zeroizing};

use crate::tls::files::file_invalid;

pub(crate) const ERR_KEY_PASSWORD_REQUIRED: &str = "the client key needs its password";
pub(crate) const ERR_KEY_DECRYPT_FAILED: &str = "the client key could not be decrypted with its password";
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

/// Parses and optionally decrypts a client private key PEM. Run on a blocking thread.
pub(crate) fn load_client_key(key_pem: &[u8], key_password: &[u8]) -> Result<LoadedKey, Error> {
    let text = std::str::from_utf8(key_pem).map_err(|_| file_invalid(ERR_KEY_UNPARSEABLE))?;
    let mut lines = text.lines().map(|l| l.trim_end_matches('\r'));
    let header = lines.find(|l| l.starts_with("-----BEGIN ") && l.ends_with("-----")).ok_or_else(|| file_invalid(ERR_KEY_UNPARSEABLE))?;

    match header {
        BEGIN_PKCS8_ENC => load_encrypted_pkcs8(lines, key_password),
        BEGIN_OPENSSH => load_openssh(text, key_password),
        BEGIN_RSA | BEGIN_EC => {
            let (headers, body) = split_pem_block(lines)?;
            let is_encrypted = headers.iter().any(|l| l.starts_with("Proc-Type:") && l.contains("ENCRYPTED"));
            if is_encrypted {
                load_legacy_encrypted(header, &headers, &body, key_password)
            } else {
                load_unencrypted(key_pem)
            }
        }
        BEGIN_PKCS8 => load_unencrypted(key_pem),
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
    let mut block_in = Zeroizing::new(Vec::with_capacity(16 + password.len() + salt.len()));
    while out.len() < key_len {
        block_in.clear();
        if let Some(ref p) = prev {
            block_in.extend_from_slice(p.as_slice());
        }
        block_in.extend_from_slice(password);
        block_in.extend_from_slice(salt);
        let digest = Zeroizing::new(md5_digest(&block_in));
        out.extend_from_slice(digest.as_slice());
        prev = Some(digest);
    }
    out.truncate(key_len);
    out
}

const MD5_S: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4,
    11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1,
    0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453,
    0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942,
    0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05,
    0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d,
    0x85845dd1, 0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

/// Pure-Rust RFC 1321 MD5 used solely for OpenSSL legacy PEM `EVP_BytesToKey` key derivation.
pub(crate) fn md5_digest(input: &[u8]) -> [u8; 16] {
    let mut padded = Zeroizing::new(Vec::with_capacity(input.len() + 72));
    padded.extend_from_slice(input);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    let bit_len = (input.len() as u64).wrapping_mul(8);
    padded.extend_from_slice(&bit_len.to_le_bytes());

    let (mut a0, mut b0, mut c0, mut d0) = (0x6745_2301u32, 0xefcd_ab89u32, 0x98ba_dcfeu32, 0x1032_5476u32);
    for chunk in padded.as_chunks::<64>().0 {
        let mut m = Zeroizing::new([0u32; 16]);
        for (slot, word) in m.iter_mut().zip(chunk.as_chunks::<4>().0) {
            *slot = u32::from_le_bytes(*word);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(MD5_K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(MD5_S[i]));
            a = temp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

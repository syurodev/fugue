//! Runtime-generated RSA keys for MySQL auth tests (no private key committed to the repo).

use aws_lc_rs::encoding::AsDer;
use aws_lc_rs::rsa::{KeySize, OaepPrivateDecryptingKey, PrivateDecryptingKey, OAEP_SHA1_MGF1SHA1};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;

pub(crate) struct TestRsaKey {
    oaep: OaepPrivateDecryptingKey,
    pub(crate) pub_pem: Vec<u8>,
}

impl TestRsaKey {
    pub(crate) fn generate() -> Self {
        let priv_key = PrivateDecryptingKey::generate(KeySize::Rsa2048).unwrap();
        let pub_der = priv_key.public_key().as_der().unwrap();
        let pub_pem = wrap_pem("PUBLIC KEY", pub_der.as_ref());
        let oaep = OaepPrivateDecryptingKey::new(priv_key).unwrap();
        Self { oaep, pub_pem }
    }

    /// Decrypts a MySQL RSA-OAEP SHA-1 response and un-XORs with `nonce`, stripping trailing NUL.
    pub(crate) fn decrypt_password(&self, ciphertext: &[u8], nonce: &[u8]) -> Option<Vec<u8>> {
        let mut out = vec![0u8; self.oaep.key_size_bytes()];
        let plain = self.oaep.decrypt(&OAEP_SHA1_MGF1SHA1, ciphertext, &mut out, None).ok()?;
        let mut unxored = plain.to_vec();
        for (i, b) in unxored.iter_mut().enumerate() {
            *b ^= nonce[i % nonce.len()];
        }
        if unxored.last() == Some(&0) {
            unxored.pop();
        }
        Some(unxored)
    }
}

fn wrap_pem(label: &str, der: &[u8]) -> Vec<u8> {
    let encoded = STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in encoded.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out.into_bytes()
}

fn der_len(len: usize) -> Vec<u8> {
    if len < 128 {
        vec![len as u8]
    } else if len < 256 {
        vec![0x81, len as u8]
    } else {
        vec![0x82, (len >> 8) as u8, (len & 0xFF) as u8]
    }
}

fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + 3 + content.len());
    out.push(tag);
    out.extend_from_slice(&der_len(content.len()));
    out.extend_from_slice(content);
    out
}

fn der_uint(bytes: &[u8]) -> Vec<u8> {
    let mut c = Vec::with_capacity(bytes.len() + 1);
    if bytes.first().is_some_and(|&b| b >= 0x80) {
        c.push(0);
    }
    c.extend_from_slice(bytes);
    der_tlv(0x02, &c)
}

/// Builds a synthetic PKCS#1 `RSAPublicKey` PEM with arbitrary modulus/exponent byte lengths.
/// Used to test the modulus/exponent bounds without storing real keys or spending CPU generating 9000-bit keys.
pub(crate) fn synthetic_rsa_pem(modulus_bytes: usize, exponent: &[u8]) -> Vec<u8> {
    let mut modulus = vec![0x01u8; modulus_bytes];
    modulus[0] = 0x80;
    modulus[modulus_bytes - 1] = 0x01;
    let mut seq = der_uint(&modulus);
    seq.extend_from_slice(&der_uint(exponent));
    let pkcs1 = der_tlv(0x30, &seq);
    wrap_pem("RSA PUBLIC KEY", &pkcs1)
}

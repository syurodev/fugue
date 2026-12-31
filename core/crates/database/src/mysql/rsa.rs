//! Bounded RSA-OAEP SHA-1 encryption for MySQL `caching_sha2_password` / `sha256_password`.
//! Parses and encrypts on a blocking thread so panics inside `mysql_common::crypto::rsa`
//! become `database.auth_failed` and oversized keys cannot stall the async runtime.

use fugue_platform::errcode::Code;
use mysql_common::crypto::rsa::{GetRandom, Pkcs1OaepPadding, PublicKey};
use zeroize::Zeroizing;

use crate::testconn::TestStep;
use crate::transport::WireErr;

/// Maximum accepted server RSA public key PEM size (4 KiB).
pub(crate) const MAX_SERVER_RSA_PEM_BYTES: usize = 4 * 1024;
/// Accepted server RSA modulus bit range (inclusive).
pub(crate) const MIN_RSA_MODULUS_BITS: u64 = 2048;
pub(crate) const MAX_RSA_MODULUS_BITS: u64 = 8192;
/// Maximum accepted server RSA public exponent bit length.
pub(crate) const MAX_RSA_EXPONENT_BITS: u64 = 32;
/// RSA-OAEP SHA-1 overhead is `2 * hLen + 2 = 42` bytes.
const OAEP_SHA1_OVERHEAD_BYTES: usize = 42;

fn auth_failed() -> WireErr {
    WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed)
}

/// Encrypts `(password || 0x00) XOR nonce` with the server's RSA public key PEM.
/// Validates PEM length, modulus/exponent bounds and plaintext fit before encrypting,
/// and runs parsing/encryption on `spawn_blocking`.
pub(crate) async fn encrypt_with_rsa_key(password: &[u8], nonce: &[u8], key_pem: &[u8]) -> Result<Vec<u8>, WireErr> {
    if nonce.is_empty() || key_pem.is_empty() || key_pem.len() > MAX_SERVER_RSA_PEM_BYTES {
        return Err(auth_failed());
    }
    let mut plain = Zeroizing::new(Vec::with_capacity(password.len() + 1));
    plain.extend_from_slice(password);
    plain.push(0x00);
    for (i, byte) in plain.iter_mut().enumerate() {
        *byte ^= nonce[i % nonce.len()];
    }
    let pem = key_pem.to_vec();
    match tokio::task::spawn_blocking(move || encrypt_rsa_blocking(&plain, &pem)).await {
        Ok(Ok(ciphertext)) => Ok(ciphertext),
        Ok(Err(())) | Err(_) => Err(auth_failed()),
    }
}

fn encrypt_rsa_blocking(plain: &[u8], key_pem: &[u8]) -> Result<Vec<u8>, ()> {
    let pub_key = PublicKey::from_pem(key_pem).map_err(|_| ())?;
    let mod_bits = pub_key.modulus().bits();
    let exp_bits = pub_key.exponent().bits();
    if !(MIN_RSA_MODULUS_BITS..=MAX_RSA_MODULUS_BITS).contains(&mod_bits) {
        return Err(());
    }
    if !(2..=MAX_RSA_EXPONENT_BITS).contains(&exp_bits) {
        return Err(());
    }
    let max_plain = pub_key.num_octets().checked_sub(OAEP_SHA1_OVERHEAD_BYTES).ok_or(())?;
    if plain.len() > max_plain {
        return Err(());
    }
    pub_key.encrypt_block(plain, Pkcs1OaepPadding::new(GetRandom)).map_err(|_| ())
}

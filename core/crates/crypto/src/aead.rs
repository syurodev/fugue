//! XChaCha20-Poly1305 over a record identity.

use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::Random;
use fugue_platform::redact::Secret;

use crate::envelope::{
    AssociatedData, Envelope, ALGORITHM_XCHACHA20_POLY1305, ENVELOPE_VERSION, MAX_CIPHERTEXT_BYTES, MAX_KEY_ID_BYTES, NONCE_BYTES,
    TAG_BYTES,
};

/// The cipher for `key`. It wipes its copy of the key when dropped.
fn cipher(key: &[u8]) -> Result<XChaCha20Poly1305, Error> {
    XChaCha20Poly1305::new_from_slice(key).map_err(|_| Error::new(Code::InvalidArgument, "aead key is invalid"))
}

pub(crate) fn fill(random: &dyn Random, buf: &mut [u8]) -> Result<(), Error> {
    random.fill(buf).map_err(|err| Error::wrap(Code::Internal, "random source failed", err))
}

/// Encrypts `plaintext` under `key`, authenticating the record identity. The record ID must be
/// allocated before sealing. The nonce is drawn from `random`: production passes the operating
/// system's source, and a source that repeats breaks the cipher.
pub fn seal(random: &dyn Random, associated_data: &AssociatedData<'_>, key: &[u8], plaintext: &[u8]) -> Result<Envelope, Error> {
    let aad = associated_data.canonical()?;
    let cipher = cipher(key)?;
    // Refused before the plaintext is copied.
    if plaintext.len() > MAX_CIPHERTEXT_BYTES - TAG_BYTES {
        return Err(Error::new(Code::InvalidArgument, "envelope ciphertext is too large"));
    }
    if associated_data.key_id.len() > MAX_KEY_ID_BYTES {
        return Err(Error::new(Code::InvalidArgument, "envelope key ID is too long"));
    }
    let mut nonce = [0; NONCE_BYTES];
    fill(random, &mut nonce)?;
    let ciphertext = cipher
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plaintext, aad: &aad })
        .map_err(|_| Error::new(Code::Internal, "encryption failed"))?;
    Ok(Envelope {
        version: ENVELOPE_VERSION,
        algorithm: ALGORITHM_XCHACHA20_POLY1305.to_owned(),
        key_id: associated_data.key_id.to_owned(),
        nonce: nonce.to_vec(),
        ciphertext,
    })
}

/// Verifies and decrypts an envelope against its record identity. A wrong key, a changed
/// identity and a tampered envelope all fail the same way, with [`Code::PermissionDenied`].
pub fn open(key: &[u8], envelope: &Envelope, associated_data: &AssociatedData<'_>) -> Result<Secret<Vec<u8>>, Error> {
    let aad = associated_data.canonical()?;
    envelope.validate()?;
    if associated_data.key_id != envelope.key_id {
        return Err(Error::new(Code::InvalidArgument, "associated data key ID does not match envelope"));
    }
    cipher(key)?
        .decrypt(XNonce::from_slice(&envelope.nonce), Payload { msg: &envelope.ciphertext, aad: &aad })
        .map(Secret::new)
        .map_err(|_| Error::new(Code::PermissionDenied, "envelope failed authentication"))
}

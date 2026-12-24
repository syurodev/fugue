//! Purpose: the core's only cryptography: XChaCha20-Poly1305 sealed envelopes bound to a record
//! identity, Argon2id key derivation, and the keyring that wraps the data key under a Master
//! Password and a recovery key. The Rust port of `internal/crypto`, with the same stored bytes.
//! Owner: storage security (FUG-601).
//! Callers: the vault, sealing and execution-store crates. Keys and plaintext leave this crate
//! only as [`fugue_platform::redact::Secret`]; no error carries them or the input it refused.

mod aead;
mod envelope;
mod json;
mod kdf;
mod keyring;

pub use aead::{open, seal};
pub use envelope::{
    AssociatedData, Envelope, ALGORITHM_XCHACHA20_POLY1305, ENVELOPE_VERSION, MAX_CIPHERTEXT_BYTES, MAX_ENVELOPE_JSON_BYTES,
    MAX_KEY_ID_BYTES,
};
pub use kdf::{derive_key, KdfParams, ALGORITHM_ARGON2ID};
pub use keyring::{Keyring, NewKeyring, DATA_KEY_BYTES, KEYRING_VERSION, MAX_KEYRING_JSON_BYTES};

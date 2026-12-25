//! The protected payload format and the session-key lifecycle the stores share, so their formats
//! cannot drift. The Rust port of `internal/sealing`.

mod cache;

pub use cache::{KeyCache, SessionKey};

use fugue_crypto::{AssociatedData, Envelope, DATA_KEY_BYTES};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::Random;
use fugue_platform::redact::Secret;
use zeroize::Zeroizing;

use crate::observe::State;
use crate::record::RecordBinding;
use crate::vault::{locked, Vault};

/// The largest plaintext of one protected payload.
pub const MAX_PAYLOAD_PLAINTEXT_BYTES: usize = 1 << 20;
/// The largest total of the protected payloads of one session.
pub const MAX_SESSION_PAYLOAD_TOTAL_BYTES: u64 = 1 << 30;

/// Whether `current + addition` passes `limit`, without overflowing.
pub fn exceeds_limit(current: u64, addition: u64, limit: u64) -> bool {
    current.checked_add(addition).is_none_or(|total| total > limit)
}

/// Opens a session key bound to its session and key identifiers.
pub fn unwrap_session_key(
    vault: &Vault,
    record_type: &str,
    session_id: &str,
    key_id: &str,
    wrapped: &[u8],
) -> Result<Secret<Vec<u8>>, Error> {
    vault
        .open_record(RecordBinding { record_type, record_id: session_id, key_id }, wrapped)
        .map_err(|err| Error::wrap(err.code(), "unwrap session key failed", err))
}

/// Draws a session key and wraps it under the vault.
pub fn generate_session_key(
    vault: &Vault,
    random: &dyn Random,
    record_type: &str,
    session_id: &str,
    key_id: &str,
) -> Result<(Secret<Vec<u8>>, SessionKey), Error> {
    // Refused before the random source is asked, as Go does; the seal checks again.
    if vault.snapshot().state != State::Unlocked {
        return Err(locked());
    }
    // Zeroizing from the start, so that every early return wipes it.
    let mut bytes = Zeroizing::new(vec![0; DATA_KEY_BYTES]);
    random.fill(&mut bytes).map_err(|err| Error::wrap(Code::Internal, "generate session key bytes failed", err))?;
    let raw = Secret::new(std::mem::take(&mut *bytes));
    let wrapped_key = vault
        .seal_record(RecordBinding { record_type, record_id: session_id, key_id }, raw.reveal())
        .map_err(|err| Error::wrap(err.code(), "wrap session key failed", err))?;
    Ok((raw, SessionKey { key_id: key_id.to_owned(), wrapped_key }))
}

/// The identity a protected payload is bound to.
#[derive(Debug, Clone, Copy)]
pub struct PayloadBinding<'a> {
    pub record_type: &'a str,
    pub session_id: &'a str,
    pub payload_id: &'a str,
    pub kind: &'a str,
    pub key_id: &'a str,
}

impl PayloadBinding<'_> {
    /// Calls `with` on the associated data: the record ID carries the lengths, so that no two
    /// identities give the same one.
    fn associated<T>(&self, with: impl FnOnce(&AssociatedData<'_>) -> T) -> T {
        let Self { record_type, session_id, payload_id, kind, key_id } = *self;
        let record_id = format!("{}:{session_id}:{}:{payload_id}:{kind}", session_id.len(), payload_id.len());
        with(&AssociatedData { record_type, record_id: &record_id, key_id })
    }
}

/// Encrypts and serializes a payload under a session key.
pub fn seal_payload(random: &dyn Random, binding: PayloadBinding<'_>, key: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, Error> {
    binding
        .associated(|associated_data| fugue_crypto::seal(random, associated_data, key, plaintext))
        .map_err(|err| Error::wrap(err.code(), "seal payload failed", err))?
        .to_json()
}

/// Authenticates and decrypts a serialized payload.
pub fn open_payload(binding: PayloadBinding<'_>, key: &[u8], envelope: &[u8]) -> Result<Secret<Vec<u8>>, Error> {
    let envelope = Envelope::from_json(envelope).map_err(|err| Error::wrap(Code::InvalidArgument, "invalid payload envelope", err))?;
    binding
        .associated(|associated_data| fugue_crypto::open(key, &envelope, associated_data))
        .map_err(|err| Error::wrap(err.code(), "open payload envelope failed", err))
}

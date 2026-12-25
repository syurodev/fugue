//! Records sealed directly under the data key.

use fugue_crypto::{AssociatedData, Envelope};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;

use crate::observe::State;
use crate::vault::{locked, Inner, Vault};

/// The largest body of one record.
pub const MAX_RECORD_PLAINTEXT_BYTES: usize = 1_000_000;
/// The largest stored record envelope that is opened.
pub const MAX_RECORD_ENVELOPE_BYTES: usize = 1_500_000;

/// The immutable identity of a host-owned record. Build `record_type` from the record's complete
/// scope and never take these values from an untrusted client.
#[derive(Debug, Clone, Copy)]
pub struct RecordBinding<'a> {
    pub record_type: &'a str,
    pub record_id: &'a str,
    pub key_id: &'a str,
}

impl<'a> RecordBinding<'a> {
    fn associated_data(&self) -> Result<AssociatedData<'a>, Error> {
        let Self { record_type, record_id, key_id } = *self;
        if record_type.is_empty() || record_id.is_empty() || key_id.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "vault record binding is incomplete"));
        }
        Ok(AssociatedData { record_type, record_id, key_id })
    }
}

fn data_key(inner: &Inner) -> Result<&[u8], Error> {
    match &inner.data_key {
        Some(key) if inner.snapshot.state == State::Unlocked => Ok(key.reveal()),
        _ => Err(locked()),
    }
}

impl Vault {
    /// Encrypts a bounded record body under the data key. The binding is authenticated with it
    /// and not stored in it.
    pub fn seal_record(&self, binding: RecordBinding<'_>, plaintext: &[u8]) -> Result<Vec<u8>, Error> {
        let inner = self.shared.read();
        let key = data_key(&inner)?;
        let associated_data = binding.associated_data()?;
        if plaintext.is_empty() || plaintext.len() > MAX_RECORD_PLAINTEXT_BYTES {
            return Err(Error::new(Code::InvalidArgument, "vault record is empty or too large"));
        }
        fugue_crypto::seal(self.shared.random.as_ref(), &associated_data, key, plaintext)
            .map_err(|err| Error::wrap(err.code(), "seal the record failed", err))?
            .to_json()
    }

    /// Authenticates and decrypts a record under the host-owned binding.
    pub fn open_record(&self, binding: RecordBinding<'_>, encoded: &[u8]) -> Result<Secret<Vec<u8>>, Error> {
        let inner = self.shared.read();
        let key = data_key(&inner)?;
        let associated_data = binding.associated_data()?;
        if encoded.is_empty() || encoded.len() > MAX_RECORD_ENVELOPE_BYTES {
            return Err(Error::new(Code::InvalidArgument, "vault record envelope is empty or too large"));
        }
        let envelope =
            Envelope::from_json(encoded).map_err(|err| Error::wrap(Code::InvalidArgument, "vault record envelope is invalid", err))?;
        let plaintext =
            fugue_crypto::open(key, &envelope, &associated_data).map_err(|err| Error::wrap(err.code(), "open the record failed", err))?;
        // A record sealed elsewhere may carry more than seal_record would accept.
        if plaintext.is_empty() || plaintext.reveal().len() > MAX_RECORD_PLAINTEXT_BYTES {
            return Err(Error::new(Code::InvalidArgument, "vault record is empty or too large"));
        }
        Ok(plaintext)
    }
}

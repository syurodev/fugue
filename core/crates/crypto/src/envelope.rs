//! The persisted form of a sealed value, and the record identity it is bound to.

use fugue_platform::errcode::{Code, Error};
use std::fmt;

use serde::de::{self, MapAccess};
use serde::Serialize;

use crate::json::{self, Base64Bytes};

/// The one envelope version. Persisted, so it never changes.
pub const ENVELOPE_VERSION: u32 = 2;
/// The one algorithm name. Persisted, so it never changes.
pub const ALGORITHM_XCHACHA20_POLY1305: &str = "xchacha20-poly1305";

pub(crate) const NONCE_BYTES: usize = 24;
pub(crate) const TAG_BYTES: usize = 16;

/// The largest ciphertext of one envelope: 1 MiB of plaintext and its tag.
pub const MAX_CIPHERTEXT_BYTES: usize = (1 << 20) + TAG_BYTES;
/// The longest key ID. It keeps the JSON of the largest envelope inside
/// [`MAX_ENVELOPE_JSON_BYTES`], even when every byte of the ID is escaped.
pub const MAX_KEY_ID_BYTES: usize = 1024;
/// The largest envelope JSON that is parsed.
pub const MAX_ENVELOPE_JSON_BYTES: usize = 1_500_000;

/// The immutable record identity authenticated with a sealed value. It is not stored in the
/// envelope: the owning record supplies it when opening.
#[derive(Debug, Clone, Copy)]
pub struct AssociatedData<'a> {
    pub record_type: &'a str,
    pub record_id: &'a str,
    pub key_id: &'a str,
}

impl AssociatedData<'_> {
    /// The authenticated bytes, `type NUL id NUL key`. A NUL inside a field is refused, or two
    /// identities could give the same bytes.
    pub(crate) fn canonical(&self) -> Result<Vec<u8>, Error> {
        let fields = [
            (self.record_type, "associated data record type is required", "associated data record type must not contain NUL"),
            (self.record_id, "associated data record ID is required", "associated data record ID must not contain NUL"),
            (self.key_id, "associated data key ID is required", "associated data key ID must not contain NUL"),
        ];
        for (value, missing, nul) in fields {
            if value.is_empty() {
                return Err(Error::new(Code::InvalidArgument, missing));
            }
            if value.contains('\0') {
                return Err(Error::new(Code::InvalidArgument, nul));
            }
        }
        Ok([self.record_type, self.record_id, self.key_id].join("\0").into_bytes())
    }
}

/// The persisted form of a sealed value. What was read from storage is untrusted until
/// [`Envelope::validate`] passes.
#[derive(Clone, PartialEq, Eq)]
pub struct Envelope {
    pub version: u32,
    pub algorithm: String,
    pub key_id: String,
    pub nonce: Vec<u8>,
    pub ciphertext: Vec<u8>,
}

/// Lengths in place of the stored bytes and the key ID, which are for the vault alone.
impl fmt::Debug for Envelope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Envelope")
            .field("version", &self.version)
            .field("algorithm", &self.algorithm)
            .field("key_id_len", &self.key_id.len())
            .field("nonce_len", &self.nonce.len())
            .field("ciphertext_len", &self.ciphertext.len())
            .finish()
    }
}

/// The written form of an [`Envelope`], in the order Go writes the fields.
#[derive(Serialize)]
pub(crate) struct EnvelopeJson<'a> {
    version: u32,
    algorithm: &'a str,
    key_id: &'a str,
    #[serde(serialize_with = "json::serialize_base64")]
    nonce: &'a [u8],
    #[serde(serialize_with = "json::serialize_base64")]
    ciphertext: &'a [u8],
}

impl<'a> From<&'a Envelope> for EnvelopeJson<'a> {
    fn from(envelope: &'a Envelope) -> Self {
        let Envelope { version, algorithm, key_id, nonce, ciphertext } = envelope;
        Self { version: *version, algorithm, key_id, nonce, ciphertext }
    }
}

fn invalid(message: &'static str) -> Error {
    Error::new(Code::InvalidArgument, message)
}

impl Envelope {
    /// Parses the stored JSON. It does not validate: see [`Envelope::validate`].
    pub fn from_json(input: &[u8]) -> Result<Self, Error> {
        json::decode(input, MAX_ENVELOPE_JSON_BYTES, "envelope is not valid JSON")
    }

    /// The stored JSON.
    pub fn to_json(&self) -> Result<Vec<u8>, Error> {
        json::encode(&EnvelopeJson::from(self))
    }

    /// Refuses an envelope this crate could not have produced. It runs before any decryption: a
    /// nonce of the wrong length would make the cipher panic.
    pub fn validate(&self) -> Result<(), Error> {
        if self.version != ENVELOPE_VERSION {
            return Err(invalid("envelope version is unsupported"));
        }
        if self.algorithm != ALGORITHM_XCHACHA20_POLY1305 {
            return Err(invalid("envelope algorithm is unsupported"));
        }
        if self.key_id.is_empty() {
            return Err(invalid("envelope key ID is required"));
        }
        if self.key_id.len() > MAX_KEY_ID_BYTES {
            return Err(invalid("envelope key ID is too long"));
        }
        if self.nonce.len() != NONCE_BYTES {
            return Err(invalid("envelope nonce has the wrong length"));
        }
        // Even an empty plaintext seals to the authentication tag.
        if self.ciphertext.len() < TAG_BYTES {
            return Err(invalid("envelope ciphertext is shorter than its tag"));
        }
        if self.ciphertext.len() > MAX_CIPHERTEXT_BYTES {
            return Err(invalid("envelope ciphertext is too large"));
        }
        Ok(())
    }

    /// The plaintext length of a valid envelope, without decrypting or authenticating it.
    pub fn plaintext_size(&self) -> Result<usize, Error> {
        self.validate()?;
        Ok(self.ciphertext.len() - TAG_BYTES)
    }
}

#[derive(Default)]
pub(crate) struct EnvelopeFields {
    version: Option<u32>,
    algorithm: Option<String>,
    key_id: Option<String>,
    nonce: Option<Base64Bytes>,
    ciphertext: Option<Base64Bytes>,
}

impl json::Object for Envelope {
    type Fields = EnvelopeFields;

    fn field<'de, A: MapAccess<'de>>(fields: &mut EnvelopeFields, name: &str, map: &mut A) -> Result<(), A::Error> {
        match name {
            "version" => json::set(&mut fields.version, map),
            "algorithm" => json::set(&mut fields.algorithm, map),
            "key_id" => json::set(&mut fields.key_id, map),
            "nonce" => json::set(&mut fields.nonce, map),
            "ciphertext" => json::set(&mut fields.ciphertext, map),
            _ => Err(de::Error::custom("unknown field")),
        }
    }

    fn finish(fields: EnvelopeFields) -> Option<Self> {
        Some(Self {
            version: fields.version?,
            algorithm: fields.algorithm?,
            key_id: fields.key_id?,
            nonce: fields.nonce?.0,
            ciphertext: fields.ciphertext?.0,
        })
    }
}

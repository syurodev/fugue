//! The keyring: the data key wrapped once under the Master Password and once under the recovery
//! key. It never holds the plaintext data key.

use std::fmt;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::Random;
use fugue_platform::redact::Secret;
use serde::de::{self, MapAccess};
use serde::Serialize;
use zeroize::Zeroizing;

use crate::aead::{fill, open, seal};
use crate::envelope::{AssociatedData, Envelope, EnvelopeJson};
use crate::json::{self, Strict};
use crate::kdf::{derive_key, KdfJson, KdfParams};

/// The one keyring version. Persisted, so it never changes.
pub const KEYRING_VERSION: u32 = 1;
/// The length of the data key.
pub const DATA_KEY_BYTES: usize = 32;
/// The largest keyring JSON that is parsed. A written one is under 1 KiB.
pub const MAX_KEYRING_JSON_BYTES: usize = 16 * 1024;

const RECOVERY_KEY_BYTES: usize = 24;

const MASTER: AssociatedData<'static> = AssociatedData { record_type: "keyring", record_id: "master", key_id: "dek" };
const RECOVERY: AssociatedData<'static> = AssociatedData { record_type: "keyring", record_id: "recovery", key_id: "dek" };

/// The persisted key material of a vault.
///
/// Unlocking and creating derive a key with Argon2id: they block for a large fraction of a second.
#[derive(Clone, PartialEq, Eq)]
pub struct Keyring {
    pub version: u32,
    pub master_kdf: KdfParams,
    pub master_wrapped: Envelope,
    pub recovery_kdf: KdfParams,
    pub recovery_wrapped: Envelope,
}

/// The version, the cost and the lengths: see [`KdfParams`] and [`Envelope`].
impl fmt::Debug for Keyring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keyring")
            .field("version", &self.version)
            .field("master_kdf", &self.master_kdf)
            .field("master_wrapped", &self.master_wrapped)
            .field("recovery_kdf", &self.recovery_kdf)
            .field("recovery_wrapped", &self.recovery_wrapped)
            .finish()
    }
}

/// The written form of a [`Keyring`], in the order Go writes the fields.
#[derive(Serialize)]
struct KeyringJson<'a> {
    version: u32,
    master_kdf: KdfJson<'a>,
    master_wrapped: EnvelopeJson<'a>,
    recovery_kdf: KdfJson<'a>,
    recovery_wrapped: EnvelopeJson<'a>,
}

/// What [`Keyring::create`] returns.
pub struct NewKeyring {
    pub keyring: Keyring,
    pub data_key: Secret<Vec<u8>>,
    /// Shown to the user once and never stored.
    pub recovery_key: Secret<String>,
}

impl fmt::Debug for NewKeyring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewKeyring")
            .field("keyring", &self.keyring)
            .field("data_key", &self.data_key)
            .field("recovery_key", &self.recovery_key)
            .finish()
    }
}

impl Keyring {
    /// A random data key wrapped under `master_password` and under a fresh recovery key.
    pub fn create(random: &dyn Random, master_password: &[u8]) -> Result<NewKeyring, Error> {
        if master_password.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "master password is required"));
        }
        let mut data_key = Zeroizing::new(vec![0; DATA_KEY_BYTES]);
        fill(random, &mut data_key)?;
        let (master_kdf, master_wrapped) = wrap(random, &MASTER, master_password, &data_key)?;
        let mut raw = Zeroizing::new([0; RECOVERY_KEY_BYTES]);
        fill(random, raw.as_mut_slice())?;
        let recovery_key = Secret::new(URL_SAFE_NO_PAD.encode(raw.as_slice()));
        let (recovery_kdf, recovery_wrapped) = wrap(random, &RECOVERY, recovery_key.reveal().as_bytes(), &data_key)?;
        let keyring = Self { version: KEYRING_VERSION, master_kdf, master_wrapped, recovery_kdf, recovery_wrapped };
        Ok(NewKeyring { keyring, data_key: Secret::new(std::mem::take(&mut *data_key)), recovery_key })
    }

    /// Parses the stored JSON. A version other than [`KEYRING_VERSION`] is refused.
    ///
    /// The error is `invalid_argument`. A keyring store wraps it as `internal`, as the Go store
    /// does: a stored keyring that does not parse is not the caller's mistake.
    pub fn from_json(input: &[u8]) -> Result<Self, Error> {
        let keyring: Self = json::decode(input, MAX_KEYRING_JSON_BYTES, "keyring is not valid JSON")?;
        keyring.check_version()?;
        Ok(keyring)
    }

    /// The stored JSON.
    pub fn to_json(&self) -> Result<Vec<u8>, Error> {
        json::encode(&KeyringJson {
            version: self.version,
            master_kdf: (&self.master_kdf).into(),
            master_wrapped: (&self.master_wrapped).into(),
            recovery_kdf: (&self.recovery_kdf).into(),
            recovery_wrapped: (&self.recovery_wrapped).into(),
        })
    }

    /// The data key, when `master_password` is right.
    pub fn unlock_with_password(&self, master_password: &[u8]) -> Result<Secret<Vec<u8>>, Error> {
        self.check_version()?;
        unwrap_data_key(&self.master_kdf, &self.master_wrapped, &MASTER, master_password, "invalid master password")
    }

    /// The data key, when `recovery_key` is right.
    pub fn unlock_with_recovery(&self, recovery_key: &[u8]) -> Result<Secret<Vec<u8>>, Error> {
        self.check_version()?;
        unwrap_data_key(&self.recovery_kdf, &self.recovery_wrapped, &RECOVERY, recovery_key, "invalid recovery key")
    }

    /// The fields are public, so a keyring need not come from [`Keyring::from_json`].
    fn check_version(&self) -> Result<(), Error> {
        if self.version != KEYRING_VERSION {
            return Err(Error::new(Code::InvalidArgument, "keyring version is unsupported"));
        }
        Ok(())
    }

    /// Rewraps the data key under a new Master Password and salt. The data key is unchanged, so
    /// records stay readable. The keyring is untouched on failure.
    pub fn change_password(&mut self, random: &dyn Random, old: &[u8], new: &[u8]) -> Result<(), Error> {
        if new.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "new master password is required"));
        }
        let data_key = self.unlock_with_password(old)?;
        let (kdf, wrapped) = wrap(random, &MASTER, new, data_key.reveal())?;
        self.master_kdf = kdf;
        self.master_wrapped = wrapped;
        Ok(())
    }
}

/// Draws a salt, derives a key from `secret` and seals the data key under it.
fn wrap(random: &dyn Random, associated_data: &AssociatedData<'_>, secret: &[u8], data_key: &[u8]) -> Result<(KdfParams, Envelope), Error> {
    let params = KdfParams::interactive(random)?;
    let key = derive_key(secret, &params)?;
    let wrapped = seal(random, associated_data, key.reveal(), data_key)?;
    Ok((params, wrapped))
}

fn unwrap_data_key(
    params: &KdfParams,
    wrapped: &Envelope,
    associated_data: &AssociatedData<'_>,
    secret: &[u8],
    failure: &'static str,
) -> Result<Secret<Vec<u8>>, Error> {
    let key = derive_key(secret, params)?;
    // One message for every cause: the caller must not learn whether the secret or the stored
    // keyring was wrong.
    let data_key = open(key.reveal(), wrapped, associated_data).map_err(|err| Error::wrap(Code::PermissionDenied, failure, err))?;
    // Only a keyring sealed by someone who knows the secret gets here with another length.
    if data_key.reveal().len() != DATA_KEY_BYTES {
        return Err(Error::new(Code::InvalidArgument, "keyring data key has the wrong length"));
    }
    Ok(data_key)
}

#[derive(Default)]
pub(crate) struct KeyringFields {
    version: Option<u32>,
    master_kdf: Option<Strict<KdfParams>>,
    master_wrapped: Option<Strict<Envelope>>,
    recovery_kdf: Option<Strict<KdfParams>>,
    recovery_wrapped: Option<Strict<Envelope>>,
}

impl json::Object for Keyring {
    type Fields = KeyringFields;

    fn field<'de, A: MapAccess<'de>>(fields: &mut KeyringFields, name: &str, map: &mut A) -> Result<(), A::Error> {
        match name {
            "version" => json::set(&mut fields.version, map),
            "master_kdf" => json::set(&mut fields.master_kdf, map),
            "master_wrapped" => json::set(&mut fields.master_wrapped, map),
            "recovery_kdf" => json::set(&mut fields.recovery_kdf, map),
            "recovery_wrapped" => json::set(&mut fields.recovery_wrapped, map),
            _ => Err(de::Error::custom("unknown field")),
        }
    }

    fn finish(fields: KeyringFields) -> Option<Self> {
        Some(Self {
            version: fields.version?,
            master_kdf: fields.master_kdf?.0,
            master_wrapped: fields.master_wrapped?.0,
            recovery_kdf: fields.recovery_kdf?.0,
            recovery_wrapped: fields.recovery_wrapped?.0,
        })
    }
}

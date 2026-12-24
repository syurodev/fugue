//! Argon2id key derivation and the bounds on its parameters.

use std::fmt;
use std::ops::RangeInclusive;

use argon2::{Algorithm, Argon2, Block, Params, Version};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::Random;
use fugue_platform::redact::Secret;
use serde::de::{self, MapAccess};
use serde::Serialize;
use zeroize::Zeroizing;

use crate::aead::fill;
use crate::json::{self, Base64Bytes};

/// The one key derivation function.
pub const ALGORITHM_ARGON2ID: &str = "argon2id";

// The bounds accept the interactive profile and keep a tampered keyring from asking for a
// multi-gigabyte allocation or minutes of work during unlock.
const MEMORY_KIB: RangeInclusive<u32> = 32_768..=262_144;
const ITERATIONS: RangeInclusive<u32> = 2..=6;
const PARALLELISM: RangeInclusive<u8> = 1..=8;
const KEY_LENGTH: RangeInclusive<u32> = 16..=64;
const SALT_LENGTH: RangeInclusive<usize> = 8..=64;

const NEW_SALT_BYTES: usize = 16;

/// The Argon2id parameters and salt, persisted next to the wrapped key so that derivation stays
/// reproducible after upgrades.
#[derive(Clone, PartialEq, Eq)]
pub struct KdfParams {
    pub algorithm: String,
    /// KiB.
    pub memory: u32,
    pub iterations: u32,
    pub parallelism: u8,
    pub key_length: u32,
    pub salt: Vec<u8>,
}

/// The cost, and the salt's length only.
impl fmt::Debug for KdfParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KdfParams")
            .field("algorithm", &self.algorithm)
            .field("memory", &self.memory)
            .field("iterations", &self.iterations)
            .field("parallelism", &self.parallelism)
            .field("key_length", &self.key_length)
            .field("salt_len", &self.salt.len())
            .finish()
    }
}

/// The written form of [`KdfParams`], in the order Go writes the fields.
#[derive(Serialize)]
pub(crate) struct KdfJson<'a> {
    algorithm: &'a str,
    memory: u32,
    iterations: u32,
    parallelism: u8,
    key_length: u32,
    #[serde(serialize_with = "json::serialize_base64")]
    salt: &'a [u8],
}

impl<'a> From<&'a KdfParams> for KdfJson<'a> {
    fn from(params: &'a KdfParams) -> Self {
        let KdfParams { algorithm, memory, iterations, parallelism, key_length, salt } = params;
        Self { algorithm, memory: *memory, iterations: *iterations, parallelism: *parallelism, key_length: *key_length, salt }
    }
}

impl KdfParams {
    /// The interactive profile (64 MiB, 3 passes, 4 lanes) with a fresh 16-byte salt. Changing
    /// the cost is a format change that needs an ADR.
    pub(crate) fn interactive(random: &dyn Random) -> Result<Self, Error> {
        let mut salt = vec![0; NEW_SALT_BYTES];
        fill(random, &mut salt)?;
        Ok(Self { algorithm: ALGORITHM_ARGON2ID.to_owned(), memory: 64 * 1024, iterations: 3, parallelism: 4, key_length: 32, salt })
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        let problem = if self.algorithm != ALGORITHM_ARGON2ID {
            "kdf algorithm is unsupported"
        } else if !MEMORY_KIB.contains(&self.memory) {
            "kdf memory is out of the allowed range"
        } else if !ITERATIONS.contains(&self.iterations) {
            "kdf iterations are out of the allowed range"
        } else if !PARALLELISM.contains(&self.parallelism) {
            "kdf parallelism is out of the allowed range"
        } else if !KEY_LENGTH.contains(&self.key_length) {
            "kdf key length is out of the allowed range"
        } else if !SALT_LENGTH.contains(&self.salt.len()) {
            "kdf salt length is out of the allowed range"
        } else {
            return Ok(());
        };
        Err(Error::new(Code::InvalidArgument, problem))
    }
}

/// Derives `params.key_length` bytes from the password. The parameters are checked before any
/// memory is allocated. It takes a large fraction of a second and `params.memory` KiB, and it
/// blocks: call it off the async runtime.
pub fn derive_key(password: &[u8], params: &KdfParams) -> Result<Secret<Vec<u8>>, Error> {
    if password.is_empty() {
        return Err(Error::new(Code::InvalidArgument, "password is required"));
    }
    params.validate()?;
    let failed = |_| Error::new(Code::Internal, "key derivation failed");
    let key_length = params.key_length as usize;
    let cost = Params::new(params.memory, params.iterations, u32::from(params.parallelism), Some(key_length)).map_err(failed)?;
    let out_of_memory = |_| Error::new(Code::Internal, "key derivation is out of memory");
    let mut blocks = Vec::new();
    blocks.try_reserve_exact(cost.block_count()).map_err(out_of_memory)?;
    blocks.resize(cost.block_count(), Block::default());
    // The working memory is derived from the password: it is wiped when dropped. A boxed slice,
    // because wiping a `Vec` writes its whole capacity a second time.
    let mut memory: Zeroizing<Box<[Block]>> = Zeroizing::new(blocks.into_boxed_slice());
    let mut key = Zeroizing::new(vec![0; key_length]);
    let hashed = hash(&Argon2::new(Algorithm::Argon2id, Version::V0x13, cost), password, &params.salt, &mut key, &mut memory);
    // Argon2 builds the key from blocks it keeps on the stack: wipe the frames `hash` used.
    zeroize::zeroize_stack::<STACK_BYTES>();
    hashed.map_err(failed)?;
    Ok(Secret::new(std::mem::take(&mut *key)))
}

/// More than the stack [`hash`] and what it calls use.
const STACK_BYTES: usize = 16 * 1024;

/// Never inlined, so that its stack lies where the wipe after it reaches.
#[inline(never)]
fn hash(argon2: &Argon2<'_>, password: &[u8], salt: &[u8], key: &mut [u8], memory: &mut [Block]) -> argon2::Result<()> {
    argon2.hash_password_into_with_memory(password, salt, key, memory)
}

#[derive(Default)]
pub(crate) struct KdfFields {
    algorithm: Option<String>,
    memory: Option<u32>,
    iterations: Option<u32>,
    parallelism: Option<u8>,
    key_length: Option<u32>,
    salt: Option<Base64Bytes>,
}

impl json::Object for KdfParams {
    type Fields = KdfFields;

    fn field<'de, A: MapAccess<'de>>(fields: &mut KdfFields, name: &str, map: &mut A) -> Result<(), A::Error> {
        match name {
            "algorithm" => json::set(&mut fields.algorithm, map),
            "memory" => json::set(&mut fields.memory, map),
            "iterations" => json::set(&mut fields.iterations, map),
            "parallelism" => json::set(&mut fields.parallelism, map),
            "key_length" => json::set(&mut fields.key_length, map),
            "salt" => json::set(&mut fields.salt, map),
            _ => Err(de::Error::custom("unknown field")),
        }
    }

    fn finish(fields: KdfFields) -> Option<Self> {
        Some(Self {
            algorithm: fields.algorithm?,
            memory: fields.memory?,
            iterations: fields.iterations?,
            parallelism: fields.parallelism?,
            key_length: fields.key_length?,
            salt: fields.salt?.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checked without deriving: the upper bounds would allocate 256 MiB.
    #[test]
    fn the_ends_of_every_bound_are_accepted() {
        let valid = |memory, iterations, parallelism, key_length, salt| {
            let params =
                KdfParams { algorithm: ALGORITHM_ARGON2ID.to_owned(), memory, iterations, parallelism, key_length, salt: vec![0; salt] };
            params.validate().is_ok()
        };
        assert!(valid(32_768, 2, 1, 16, 8));
        assert!(valid(262_144, 6, 8, 64, 64));
        assert!(!valid(32_768, 2, 1, 16, 7));
        assert!(!valid(32_768, 2, 1, 16, 65));
    }
}

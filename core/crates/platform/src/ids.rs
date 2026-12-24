//! The identifier and randomness port: time-ordered identifiers and a source of random bytes.
//! It is the only place outside the crypto module that reads the operating system's random source.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use uuid::{Builder, Uuid};

use crate::clock::Clock;

/// Bytes of randomness in a version 7 identifier.
const RANDOM_BYTES: usize = 10;

/// The random source could not supply the bytes.
#[derive(Debug, thiserror::Error)]
#[error("read random bytes: {0}")]
pub struct RandomError(#[source] pub Box<dyn std::error::Error + Send + Sync>);

/// Fills buffers with random bytes.
pub trait Random: Send + Sync {
    /// Fills all of `buf`, or fails.
    fn fill(&self, buf: &mut [u8]) -> Result<(), RandomError>;
}

/// The operating system's cryptographic source.
#[derive(Debug, Clone, Copy, Default)]
pub struct OsRandom;

impl Random for OsRandom {
    fn fill(&self, buf: &mut [u8]) -> Result<(), RandomError> {
        getrandom::fill(buf).map_err(|err| RandomError(err.to_string().into()))
    }
}

/// Returns identifiers. They are strings, as the stored records and the Host API carry them.
pub trait IdGenerator: Send + Sync {
    /// A new identifier.
    fn new_id(&self) -> Result<String, RandomError>;
}

/// RFC 9562 version 7 identifiers: a 48-bit millisecond timestamp followed by random bits, so
/// identifiers sort by creation time. Two identifiers made in the same millisecond are ordered
/// only by their random part.
pub struct UuidV7 {
    clock: Arc<dyn Clock>,
    random: Arc<dyn Random>,
}

impl UuidV7 {
    /// A generator reading time from `clock` and bits from `random`.
    pub fn new(clock: Arc<dyn Clock>, random: Arc<dyn Random>) -> Self {
        Self { clock, random }
    }
}

/// Milliseconds since the epoch, rounded down, in two's complement: the identifier keeps the low
/// 48 bits, as the Go host does for any time.
fn unix_millis(time: SystemTime) -> u64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_millis() as u64,
        Err(before) => (before.duration().as_nanos().div_ceil(1_000_000) as u64).wrapping_neg(),
    }
}

impl IdGenerator for UuidV7 {
    fn new_id(&self) -> Result<String, RandomError> {
        let mut random = [0; RANDOM_BYTES];
        self.random.fill(&mut random)?;
        let id = Builder::from_unix_timestamp_millis(unix_millis(self.clock.now()), &random).into_uuid();
        Ok(id.hyphenated().to_string())
    }
}

/// `<prefix>-1`, `<prefix>-2`, ... for tests that want readable, predictable identifiers.
#[derive(Debug)]
pub struct Sequence {
    prefix: String,
    last: AtomicU64,
}

impl Sequence {
    /// A sequence with the given prefix.
    pub fn new(prefix: impl Into<String>) -> Self {
        Self { prefix: prefix.into(), last: AtomicU64::new(0) }
    }
}

impl IdGenerator for Sequence {
    fn new_id(&self) -> Result<String, RandomError> {
        let next = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        Ok(format!("{}-{next}", self.prefix))
    }
}

/// Whether `s` is a canonical lowercase UUID, as the Host API requires of a `command_id`.
pub fn is_uuid(s: &str) -> bool {
    let mut canonical = Uuid::encode_buffer();
    Uuid::try_parse(s).is_ok_and(|id| id.hyphenated().encode_lower(&mut canonical) == s)
}

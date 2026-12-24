//! Keeps secrets out of logs, errors and output: [`Secret`] hides its value from every formatter
//! and zeroizes it on drop, and [`secret_key`] names the fields whose values must be masked.

use std::fmt;
use std::sync::LazyLock;

use regex::Regex;
use zeroize::{Zeroize, Zeroizing};

/// What a redacted value shows.
pub const MASK: &str = "[redacted]";

/// The names this crate masks on top of the Go host's: the Go core is frozen, so its pattern stays.
macro_rules! extra_names {
    () => {
        "api[-_. ]?key|private[-_. ]?key|authorization|cookie|bearer|passwd|recovery[-. ]key"
    };
}

#[cfg(test)]
pub(crate) const EXTRA_NAMES: &str = extra_names!();

/// The Go host's pattern, unchanged, followed by the extra names: both engines fold case by the
/// same Unicode rules (`tests/redact.rs`).
pub(crate) const SECRET_KEY_PATTERN: &str =
    concat!("(?i)token|secret|password|passphrase|recovery_?key|apikey|credential|privatekey", "|", extra_names!());

static SECRET_KEY: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(SECRET_KEY_PATTERN).ok());

/// Whether a field name looks like it names a secret. Matching takes time linear in the key and
/// does not bound its length: keys are expected to be literals of the program. A pattern that did
/// not compile would mask every field.
pub fn secret_key(key: &str) -> bool {
    SECRET_KEY.as_ref().is_none_or(|pattern| pattern.is_match(key))
}

pub(crate) mod sealed {
    pub trait Sealed {}
}

/// The buffers a [`Secret`] may hold: those whose bytes live on the heap, so that moving one in
/// copies nothing. An array would leave an unwiped copy on the stack.
pub trait Buffer: Zeroize + AsRef<[u8]> + sealed::Sealed {}

impl sealed::Sealed for String {}
impl sealed::Sealed for Vec<u8> {}
impl sealed::Sealed for Box<[u8]> {}
impl Buffer for String {}
impl Buffer for Vec<u8> {}
impl Buffer for Box<[u8]> {}

/// A value that must not reach logs, errors, JSON or test output. `Debug` and `Display` print
/// [`MASK`], there is no `Serialize` or comparison, and [`Secret::reveal`] is the single way to
/// read it, which makes each use easy to find in review. The value is zeroized on drop.
///
/// Moving a buffer in copies no bytes. What the buffer left behind before that is not wiped: a
/// borrowed source it was copied from, or the old allocations of a buffer that grew while it was
/// filled.
#[derive(Clone, Default)]
pub struct Secret<T: Buffer = String>(Zeroizing<T>);

impl<T: Buffer> Secret<T> {
    /// Takes ownership of `value`.
    pub fn new(value: T) -> Self {
        Self(Zeroizing::new(value))
    }

    /// The protected value. Call it only at the point of use.
    pub fn reveal(&self) -> &T {
        &self.0
    }

    /// Whether the secret holds no bytes.
    pub fn is_empty(&self) -> bool {
        (*self.0).as_ref().is_empty()
    }
}

impl<T: Buffer> fmt::Debug for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(MASK)
    }
}

impl<T: Buffer> fmt::Display for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(MASK)
    }
}

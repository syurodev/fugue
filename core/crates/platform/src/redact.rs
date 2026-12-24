//! Keeps secrets out of logs, errors and output: [`Secret`] hides its value from every formatter
//! and zeroizes it on drop, and [`secret_key`] names the fields whose values must be masked.

use std::fmt;
use std::sync::LazyLock;

use regex::Regex;
use zeroize::{Zeroize, Zeroizing};

/// What a redacted value shows.
pub const MASK: &str = "[redacted]";

/// The Go host's pattern, unchanged: both engines fold case by the same Unicode rules
/// (`tests/redact.rs`).
const SECRET_KEY_PATTERN: &str = "(?i)token|secret|password|passphrase|recovery_?key|apikey|credential|privatekey";

static SECRET_KEY: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(SECRET_KEY_PATTERN).ok());

/// Whether a field name looks like it names a secret. A pattern that did not compile would mask
/// every field.
pub fn secret_key(key: &str) -> bool {
    SECRET_KEY.as_ref().is_none_or(|pattern| pattern.is_match(key))
}

/// A value that must not reach logs, errors, JSON or test output. `Debug` and `Display` print
/// [`MASK`], there is no `Serialize` or comparison, and [`Secret::reveal`] is the single way to
/// read it, which makes each use easy to find in review. The value is zeroized on drop.
///
/// Build it from an owned buffer: moving one in copies nothing, while a borrowed source stays
/// where it was.
#[derive(Clone, Default)]
pub struct Secret<T: Zeroize = String>(Zeroizing<T>);

impl<T: Zeroize> Secret<T> {
    /// Takes ownership of `value`.
    pub fn new(value: T) -> Self {
        Self(Zeroizing::new(value))
    }

    /// The protected value. Call it only at the point of use.
    pub fn reveal(&self) -> &T {
        &self.0
    }
}

impl<T: Zeroize + AsRef<[u8]>> Secret<T> {
    /// Whether the secret holds no bytes.
    pub fn is_empty(&self) -> bool {
        (*self.0).as_ref().is_empty()
    }
}

impl<T: Zeroize> fmt::Debug for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(MASK)
    }
}

impl<T: Zeroize> fmt::Display for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(MASK)
    }
}

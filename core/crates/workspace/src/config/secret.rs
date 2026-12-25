//! Whether a configuration value holds a secret: the detector of `fugue-secrets`, without known
//! values.

use std::sync::LazyLock;

use regex::Regex;

/// Wider than the detector, which wants a whole well formed block.
static HEADER: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----").ok());

/// Whether `text` holds something that looks like a secret.
pub fn contains_secret(text: &str) -> bool {
    !fugue_secrets::find(text).is_empty()
        // A pattern that did not compile would hide secrets, so it counts as found.
        || (text.contains("-----BEGIN ") && HEADER.as_ref().is_none_or(|re| re.is_match(text)))
}

//! The parts of a URL for a caller with a rule of its own, read as the policy reads them.

use crate::go_url;

/// A URL as the Go host's `url.Parse` reads it. Hosts and paths are decoded bytes, which a
/// percent escape can make something other than UTF-8. It has no `Debug`.
pub struct UrlParts {
    /// Lower-case; empty when there is none.
    pub scheme: String,
    /// The host with its port and, for an IP literal, its brackets.
    pub host: Vec<u8>,
    /// The host without port and brackets.
    pub hostname: Vec<u8>,
    /// The digits of the port; empty when there is none.
    pub port: Vec<u8>,
    /// The path; empty for an opaque URL.
    pub path: Vec<u8>,
}

/// The parts of `raw`; `None` where Go's `url.Parse` fails.
pub fn url_parts(raw: &str) -> Option<UrlParts> {
    let parsed = go_url::parse(raw)?;
    let (hostname, port) = (parsed.hostname().to_vec(), parsed.port().to_vec());
    Some(UrlParts { scheme: parsed.scheme, host: parsed.host, hostname, port, path: parsed.path })
}

/// The user information and the query of `raw` as written, neither decoded. Use it only with a
/// URL [`url_parts`] reads; [`crate::path_unescape`] decodes a part of them.
pub fn url_user_and_query(raw: &str) -> (Option<&str>, &str) {
    go_url::user_and_query(raw)
}

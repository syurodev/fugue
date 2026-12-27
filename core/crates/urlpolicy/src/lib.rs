//! Purpose: the one policy for the addresses of a message: which URL a click may open, which remote
//! image may load, how a bare link reads as a badge and which network addresses a fetch may connect
//! to. The Rust port of `internal/urlpolicy`; it never accepts what the Go package refuses.
//! Owner: transcript (FUG-619).
//! Callers: `fugue-transcript`, `fugue-workitems` (the parts of a browse address),
//! `fugue-database` (the parts of a connection URL) and, once ported, the remote image fetcher.
//! It is pure: no I/O, no DNS, and no `Debug` output or error carries an address.

mod badge;
mod classify;
mod go_url;
mod parts;
mod public;

pub use badge::{classify_badge, Badge, BadgeKind};
pub use classify::{classify_image_src, classify_link, image_host, Image, Kind, Link};
pub use go_url::path_unescape;
pub use parts::{url_parts, url_user_and_query, UrlParts};
pub use public::{is_blocked_address, is_blocked_socket_address, is_invisible_rune, is_public_https_url};

#[cfg(test)]
mod tests;

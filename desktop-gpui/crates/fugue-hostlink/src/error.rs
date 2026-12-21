//! Typed errors of the Host API link. The UI maps each variant to a state screen, so nothing here is a
//! string to parse. Host error messages are never logged: they are shown only after the host redacted them.

use thiserror::Error;

use super::pb::host::ErrorDetail;

/// Why discovery or the socket failed a trust check (ES-05). Nothing was sent when one of these is raised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UntrustedReason {
    UnsupportedPlatform,
    /// Not a directory, not owned by the user, or group or other can access it.
    NotPrivateDirectory,
    /// `host.json` is not a regular file owned by the user with no group or other access.
    NotPrivateFile,
    /// The socket is not a socket owned by the user with no group or other access, or its path is relative.
    NotPrivateSocket,
    /// A link where a real file or directory is required.
    Symlink,
    TooLarge,
    /// The process on the other end of the socket runs as another user.
    ForeignPeer,
}

impl UntrustedReason {
    pub fn describe(self) -> &'static str {
        match self {
            Self::UnsupportedPlatform => "this platform has no host trust check",
            Self::NotPrivateDirectory => "the host directory is not private to your user",
            Self::NotPrivateFile => "the host discovery file is not private to your user",
            Self::NotPrivateSocket => "the host socket is not private to your user",
            Self::Symlink => "a symlink stands where the host directory or file should be",
            Self::TooLarge => "the host discovery file is too large",
            Self::ForeignPeer => "the host socket is served by another user",
        }
    }
}

#[derive(Debug, Error)]
pub enum LinkError {
    /// No host has written discovery here, or nobody listens on its socket.
    #[error("no Fugue host is running")]
    NotRunning,
    #[error("untrusted host: {}", .0.describe())]
    Untrusted(UntrustedReason),
    /// The host speaks none of the API versions this client supports.
    #[error("the host supports API versions {host_versions:?}, this app supports v1")]
    VersionMismatch { host_versions: Vec<String> },
    /// The connection dropped, or a stream ended without its end-stream message. Never a normal end.
    #[error("the connection to the host was lost")]
    Unavailable,
    /// The host answered with a Connect error.
    #[error("the host refused the call ({})", .0.code)]
    Refused(Box<HostError>),
    /// The call is not on the allowlist; nothing was sent.
    #[error("the call {0} is not allowed")]
    NotAllowed(String),
    /// The request is over the cap of its method; nothing was sent.
    #[error("the request for {0} is larger than its method allows")]
    RequestTooLarge(String),
    #[error("the host sent something this client cannot read: {0}")]
    Protocol(&'static str),
    /// Discovery exists but cannot be used (malformed, no socket path, bad data directory).
    #[error("host discovery is unusable: {0}")]
    Discovery(&'static str),
}

/// The longest user message the client keeps; the host sends at most as many bytes.
pub const MAX_USER_MESSAGE_BYTES: usize = 256;

/// A Connect error as the host sent it, reduced to what a client may act on: the Connect status code, and the
/// host's `ErrorDetail` (the public error code and a few numbers). The host's message text is dropped on
/// purpose: it is not for display, and it is never logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostError {
    /// The Connect status code in its wire spelling, for example `not_found` or `resource_exhausted`.
    pub code: String,
    /// The public detail, when the host attached a valid one.
    pub detail: Option<ErrorDetail>,
}

impl HostError {
    /// The host's public error code, for example `vault.locked`.
    pub fn public_code(&self) -> Option<&str> {
        self.detail.as_ref().map(|d| d.code.as_str()).filter(|c| !c.is_empty())
    }

    /// The sentence the host wrote for the user (a stopped session that cannot resume), when it sent one: plain text of at
    /// most `MAX_USER_MESSAGE_BYTES` with no control character, else `None` and the client words the code itself.
    pub fn user_message(&self) -> Option<&str> {
        let text = self.detail.as_ref().map(|d| d.user_message.as_str())?;
        (!text.is_empty() && text.len() <= MAX_USER_MESSAGE_BYTES && !text.chars().any(char::is_control)).then_some(text)
    }

    /// The retry delay the host asked for, 0 when it gave none.
    pub fn retry_after_seconds(&self) -> u64 {
        self.detail.as_ref().map_or(0, |d| u64::try_from(d.retry_after_seconds).unwrap_or(0))
    }
}

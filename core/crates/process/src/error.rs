//! What can go wrong, as [`fugue_platform::errcode::Error`] values that carry a [`Kind`].

use std::error::Error as StdError;

use fugue_platform::errcode::{Code, Error};

/// The failure a caller may branch on. The counterpart of the Go sentinels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The executable does not exist.
    BinaryNotFound,
    /// The file exists and cannot be executed.
    NotExecutable,
    /// The launch failed.
    StartFailed,
    /// Reading the output of the process failed.
    ReadFailed,
    /// An output frame is over the size limit.
    FrameTooLarge,
    /// A line to write holds a newline inside it.
    InvalidFrame,
    /// Stdin was closed, or the process ended.
    StdinClosed,
    /// The recorded identity cannot be verified.
    IdentityMismatch,
    /// The recorded process could not be read, so nothing is known about it.
    Unreadable,
    /// The recorded leader is gone and nothing contained its tree, so descendants may still run.
    LeaderGone,
}

impl Kind {
    fn code(self) -> Code {
        match self {
            Self::BinaryNotFound => Code::NotFound,
            Self::NotExecutable => Code::PermissionDenied,
            Self::StartFailed | Self::ReadFailed => Code::Internal,
            Self::FrameTooLarge => Code::FrameTooLarge,
            Self::InvalidFrame => Code::InvalidArgument,
            Self::StdinClosed | Self::IdentityMismatch | Self::LeaderGone => Code::FailedPrecondition,
            Self::Unreadable => Code::Unavailable,
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::BinaryNotFound => "process binary not found",
            Self::NotExecutable => "binary is not executable",
            Self::StartFailed => "process start failed",
            Self::ReadFailed => "read process output",
            Self::FrameTooLarge => "frame exceeds the size limit",
            Self::InvalidFrame => "process: line contains interior newline",
            Self::StdinClosed => "process stdin is closed",
            Self::IdentityMismatch => "process identity does not match live process",
            Self::Unreadable => "the recorded process cannot be read",
            Self::LeaderGone => "the recorded leader is gone and its tree was not contained",
        }
    }

    pub(crate) fn error(self) -> Error {
        Error::wrap(self.code(), self.message(), Marker(self))
    }

    /// The error with what failed. `detail` must hold no secret.
    pub(crate) fn because(self, detail: impl std::fmt::Display) -> Error {
        Error::wrap(self.code(), format!("{}: {detail}", self.message()), Marker(self))
    }
}

#[derive(Debug)]
struct Marker(Kind);

impl std::fmt::Display for Marker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.message())
    }
}

impl StdError for Marker {}

/// The [`Kind`] of the first error of this crate in `err`'s chain.
pub fn kind_of(err: &(dyn StdError + 'static)) -> Option<Kind> {
    std::iter::successors(Some(err), |err| (*err).source()).find_map(|link| link.downcast_ref::<Marker>()).map(|marker| marker.0)
}

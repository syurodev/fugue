//! Why a walk of `fsys` stopped.

use std::io;

/// Why a walk stopped.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Walk {
    /// It would leave the directory.
    Outside,
    /// An element does not exist or is not what a path needs.
    Missing,
    /// The system refused.
    Failed,
    /// The permissions of the user refused.
    Denied,
}

/// `other`, unless the permissions of the user are what refused.
pub(crate) fn stopped(err: impl Into<io::Error>, other: Walk) -> Walk {
    match err.into().kind() {
        io::ErrorKind::PermissionDenied => Walk::Denied,
        _ => other,
    }
}

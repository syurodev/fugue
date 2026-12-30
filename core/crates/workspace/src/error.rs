//! The errors of the workspace model: the codes of the Go package and fixed messages, never a path.

use fugue_platform::errcode::Code;

pub type Result<T> = std::result::Result<T, Error>;

/// What failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    OwnershipInvalid,
    PathDenied,
    /// The permissions of the user forbid it.
    PermissionDenied,
    RootMissing,
    RootInvalid,
    NotFound,
    AlreadyExists,
    ConfigInvalid,
    ConfigTooLarge,
    ConfigUnconfirmed,
    ConfigChanged,
    IdInvalid,
    ConfirmationRequired,
    DeleteFailed,
    PathOutsideRoot,
    FileNotFound,
    FileTooLarge,
    NotText,
    FileChanged,
    FileReadOnly,
    WriteFailed,
    TooManyOpenFiles,
    ImagePathNotAllowed,
    ImageNotFound,
    ImageTooLarge,
    ImageUnsupported,
}

impl Kind {
    /// The code a client sees. The codes Go keeps to itself are folded as its service folds them.
    pub fn code(self) -> Code {
        match self {
            Self::OwnershipInvalid | Self::DeleteFailed => Code::WorkspaceOwnershipInvalid,
            Self::PathDenied | Self::PermissionDenied => Code::WorkspacePathDenied,
            Self::RootMissing => Code::WorkspaceRootMissing,
            Self::RootInvalid => Code::WorkspaceRootInvalid,
            Self::NotFound | Self::IdInvalid => Code::WorkspaceNotFound,
            Self::AlreadyExists => Code::WorkspaceAlreadyExists,
            Self::ConfigInvalid => Code::WorkspaceConfigInvalid,
            Self::ConfigTooLarge => Code::WorkspaceConfigTooLarge,
            Self::ConfigUnconfirmed | Self::ConfirmationRequired => Code::WorkspaceConfigUnconfirmed,
            Self::ConfigChanged => Code::WorkspaceConfigChanged,
            Self::PathOutsideRoot => Code::WorkspacePathOutsideRoot,
            Self::FileNotFound => Code::WorkspaceFileNotFound,
            Self::FileTooLarge | Self::TooManyOpenFiles => Code::WorkspaceFileTooLarge,
            Self::NotText => Code::WorkspaceNotText,
            Self::FileChanged => Code::WorkspaceFileChanged,
            Self::FileReadOnly => Code::WorkspaceFileReadOnly,
            Self::WriteFailed => Code::Internal,
            Self::ImagePathNotAllowed => Code::ImagePathNotAllowed,
            Self::ImageNotFound => Code::ImageNotFound,
            Self::ImageTooLarge => Code::ImageTooLarge,
            Self::ImageUnsupported => Code::ImageUnsupportedType,
        }
    }
}

/// A failure with a fixed message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: Kind,
    message: &'static str,
    /// The configuration key at fault, never its value.
    pub key: Option<String>,
    /// The current content version of a [`Kind::FileChanged`]; `None` when the file is gone.
    pub version: Option<String>,
    /// The line and column of a configuration that could not be read, from 1.
    pub position: Option<(u32, u32)>,
    /// The way to the value at fault, until the position is found.
    pub(crate) trail: Vec<crate::config::Step>,
    /// The trail ends at a key nobody takes.
    pub(crate) unknown: bool,
}

impl Error {
    pub(crate) fn new(kind: Kind, message: &'static str) -> Self {
        Self { kind, message, key: None, version: None, position: None, trail: Vec::new(), unknown: false }
    }

    /// What a [`crate::Records`] answers when the database cannot be reached.
    pub fn unreached() -> Self {
        Self::new(Kind::WriteFailed, "the workspace table could not be reached")
    }

    pub fn message(&self) -> &'static str {
        self.message
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind.code(), self.message)?;
        match &self.key {
            Some(key) => write!(f, " [key {}]", key.escape_debug()),
            None => Ok(()),
        }
    }
}

impl std::error::Error for Error {}

impl From<Error> for fugue_platform::errcode::Error {
    fn from(err: Error) -> Self {
        Self::new(err.kind.code(), err.message)
    }
}

//! What a client is told when the workspace model refuses: the port of `publicWorkspaceError` in
//! `internal/app/workspace_service.go`. Only a code, a fixed sentence and, for a configuration,
//! the key and place leave the host.

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::host::v1::ErrorDetail;
use fugue_rpc::RpcError;
use fugue_workspace::{Error as Refused, Kind};

use crate::errors::{refusal, rpc_error};

#[rustfmt::skip]
fn public(kind: Kind) -> (Code, &'static str) {
    match kind {
        Kind::NotFound | Kind::IdInvalid => (Code::WorkspaceNotFound, "workspace was not found"),
        Kind::AlreadyExists => (Code::WorkspaceAlreadyExists, "workspace already exists"),
        Kind::ConfigInvalid => (Code::WorkspaceConfigInvalid, "workspace configuration is invalid"),
        Kind::ConfigTooLarge => (Code::WorkspaceConfigTooLarge, "workspace configuration exceeds 256 KiB"),
        Kind::ConfigChanged => (Code::WorkspaceConfigChanged, "workspace configuration changed since it was reviewed"),
        Kind::ConfigUnconfirmed => (Code::WorkspaceConfigUnconfirmed, "workspace configuration requires confirmation"),
        Kind::ConfirmationRequired => (Code::WorkspaceConfigUnconfirmed, "workspace deletion requires matching confirmation"),
        Kind::DeleteFailed => (Code::WorkspaceOwnershipInvalid, "workspace state could not be safely removed"),
        Kind::RootMissing => (Code::WorkspaceRootMissing, "workspace root is missing"),
        Kind::RootInvalid => (Code::WorkspaceRootInvalid, "workspace root is invalid"),
        Kind::PathDenied => (Code::WorkspacePathDenied, "workspace path is not allowed"),
        Kind::PermissionDenied => (Code::WorkspacePathDenied, "there is no permission to read the file"),
        Kind::OwnershipInvalid => (Code::WorkspaceOwnershipInvalid, "workspace ownership or permissions are invalid"),
        Kind::PathOutsideRoot => (Code::WorkspacePathOutsideRoot, "the path is outside the workspace root"),
        Kind::FileNotFound => (Code::WorkspaceFileNotFound, "the file was not found in the workspace root"),
        Kind::FileTooLarge => (Code::WorkspaceFileTooLarge, "the file exceeds the 1 MiB limit"),
        Kind::NotText => (Code::WorkspaceNotText, "the file is not UTF-8 text"),
        Kind::FileChanged => (Code::WorkspaceFileChanged, "the file changed on disk since it was read"),
        Kind::FileReadOnly => (Code::WorkspaceFileReadOnly, "the file is read-only"),
        Kind::TooManyOpenFiles => (Code::InvalidArgument, "too many files are open (at most 256)"),
        Kind::ImagePathNotAllowed => (Code::ImagePathNotAllowed, "the image path is not allowed"),
        Kind::ImageNotFound => (Code::ImageNotFound, "the image was not found"),
        Kind::ImageTooLarge => (Code::ImageTooLarge, "the image exceeds the size limit"),
        Kind::ImageUnsupported => (Code::ImageUnsupportedType, "the file is not a supported image"),
        Kind::WriteFailed => (Code::Internal, "workspace operation failed"),
    }
}

/// What a client may see of `err`.
pub(super) fn public_error(err: &Refused) -> Error {
    let (code, message) = public(err.kind);
    let mut message = message.to_owned();
    if err.kind == Kind::ConfigInvalid {
        if let Some(key) = err.key.as_deref().filter(|key| !key.is_empty()) {
            message.push_str(" at key ");
            message.push_str(key);
        }
        if let Some((line, column)) = err.position {
            message.push_str(&format!(" (line {line}, column {column})"));
        }
    }
    Error::new(code, message)
}

/// The refusal for `err`.
pub(super) fn refused(err: Refused) -> RpcError {
    let error = public_error(&err);
    match err.kind {
        Kind::FileChanged => refusal(&error, ErrorDetail { current_version: err.version.unwrap_or_default(), ..Default::default() }),
        _ => rpc_error(&error),
    }
}

/// A refusal of the service itself.
pub(super) fn said(code: Code, message: &'static str) -> RpcError {
    rpc_error(&Error::new(code, message))
}

//! What a vendor session call may tell its client: fixed messages under typed codes. Nothing the
//! vendor process wrote passes through. The port of `publicVendorError`.

use fugue_platform::errcode::{self, Code, Error};
use fugue_proto::generated::fugue::host::v1::ErrorDetail;
use fugue_rpc::RpcError;
use fugue_vendorstore::{refusal_of, Refusal};
use fugue_workspace::{Error as WorkspaceError, Kind as Workspace};

use super::Unread;
use crate::errors::refusal;
use crate::services::workspace::SILENT;

const FAILED: &str = "the vendor session operation failed";
const ACTOR_FAILED: &str = "vendor session operation failed";

/// The sessions counted against the cap that refused a start.
#[derive(Debug, Clone, Copy)]
pub(super) struct Capacity {
    pub(super) running: i64,
    pub(super) limit: i64,
    /// `machine` or `account`.
    pub(super) scope: &'static str,
}

/// A refusal that can be answered again to a retry of the same command.
#[derive(Debug, Clone)]
pub(super) struct Failed {
    pub(super) code: Code,
    message: String,
    /// The message is a fixed sentence written for the user.
    for_user: bool,
    capacity: Option<Capacity>,
    /// Nothing happened, so the outcome is not kept for the retries of its command id.
    pub(super) unsent: bool,
}

impl Failed {
    pub(super) fn new(code: Code, message: &'static str) -> Self {
        Self { code, message: message.to_owned(), for_user: false, capacity: None, unsent: false }
    }

    /// A refusal with a sentence for the user, of a call that reached nothing: it may be tried
    /// again under the same command id.
    pub(super) fn unsent(code: Code, message: &'static str) -> Self {
        Self { unsent: true, ..Self::user(code, message) }
    }

    pub(super) fn user(code: Code, message: &'static str) -> Self {
        Self { for_user: true, ..Self::new(code, message) }
    }

    pub(super) fn capacity(capacity: Capacity) -> Self {
        let failed = Self::new(Code::VendorCapacity, "the host already runs the maximum number of vendor sessions");
        Self { capacity: Some(capacity), ..failed }
    }

    /// A message with a file that cannot go, refused before anything started. The sentence is
    /// the host's own and names the file, so it is not one of the fixed set.
    pub(super) fn too_large(sentence: String) -> Self {
        Self { code: Code::VendorAttachmentTooLarge, message: sentence, for_user: false, capacity: None, unsent: true }
    }

    /// The same refusal, of a call that reached nothing.
    pub(super) fn untouched(self) -> Self {
        Self { unsent: true, ..self }
    }

    /// An error as it is, when its code and message are already the public ones.
    pub(super) fn keep(err: &Error) -> Self {
        let (code, message) = errcode::expose(err);
        let for_user = errcode::user_message_of(err).is_some();
        Self { code, message, for_user, capacity: None, unsent: false }
    }

    #[cfg(test)]
    pub(super) fn message(&self) -> &str {
        &self.message
    }

    pub(super) fn rpc(&self) -> RpcError {
        let mut detail = ErrorDetail::default();
        if let Some(capacity) = self.capacity {
            detail.running_sessions = capacity.running;
            detail.session_limit = capacity.limit;
            detail.session_limit_scope = capacity.scope.to_owned();
        }
        if self.code == Code::VendorAttachmentTooLarge {
            detail.user_message.clone_from(&self.message);
        }
        let err = match (self.for_user, self.code) {
            (true, _) => Error::user(self.code, leak(&self.message)),
            // The sentence names a file: it goes to the user only, not where an error's words may be logged.
            (false, Code::VendorAttachmentTooLarge) => Error::new(self.code, "an attached file is too large to send"),
            (false, _) => Error::new(self.code, self.message.clone()),
        };
        refusal(&err, detail)
    }
}

/// The user sentences are a fixed set, all `'static` where they are made.
fn leak(message: &str) -> &'static str {
    USER_MESSAGES.iter().copied().find(|fixed| *fixed == message).unwrap_or(FAILED)
}

pub(super) const TOO_MANY_WAITING: &str =
    "Claude has not taken the earlier messages yet, so this one was not sent. Wait until it takes one.";
pub(super) const NOT_WAITING: &str = "That message is not waiting for Claude, so nothing was asked of it.";
pub(super) const SEND_NOW_NOT_OFFERED: &str =
    "Claude cannot take a waiting message at once in this session. It takes it at the next break in its work.";
pub(super) const SEND_NOW_REFUSED: &str = "Claude did not accept the request. It takes the message at the next break in its work.";
pub(super) const NOTHING_SENT: &str = "The session was busy, so nothing was sent to the vendor. Try again.";
pub(super) const RESUME_NOT_STOPPED: &str = "The session is still active; only a stopped session can be resumed.";
pub(super) const RESUME_NO_HANDLE: &str =
    "The vendor has not reported a session id for this session, so it cannot be resumed. Start a new session.";
pub(super) const RESUME_NO_VENDOR: &str = "This vendor cannot resume a session. Start a new session.";
pub(super) const RESUME_UNPROVED: &str =
    "The previous process may still be running on this conversation. Restart the Fugue host, then resume.";
/// A message does not resume while something of the old process may still run; the user's Resume does.
pub(super) const RESUME_REQUIRED: &str =
    "The previous process has ended, but something it started may still be running. Press Resume to continue this session.";
pub(super) const RESUME_REFUSED_UNPROVED: &str = "The process of a resume that was closed may still be running on this conversation. \
     Make sure it has ended, then restart the Fugue host and resume.";
pub(super) const RESUME_NO_CWD: &str = "The working directory of this session no longer exists. Restore it or start a new session.";

pub(super) const CLOSED_WHILE_STARTING: &str = "The session was closed while it was starting.";

pub(super) const ACCOUNT_NOT_CONFIGURED: &str = "The account of this session is not configured on this host, so nothing was started. \
     Configure it again, or start a new session.";
pub(super) const ACCOUNT_REMOVED: &str = "The account of this session is no longer configured on this host, so nothing was sent. \
     Configure it again, or close the session.";
pub(super) const ACCOUNT_HOME: &str = "The folder of this session's account cannot be used, so nothing was started. See the host log.";
pub(super) const ACCOUNT_CASE: &str =
    "Extra accounts that differ only in letter case share one folder, so neither is used and nothing was \
     started. Rename one in the host configuration, then restart the host.";
pub(super) const ACCOUNT_BORROWED: &str =
    "The vendor does not say that this account is signed in with its own sign-in, so nothing was started. \
     Sign the account in, and keep API keys and key helpers out of the vendor settings, shared and of this project.";
pub(super) const ACCOUNT_SIGNED_OUT: &str =
    "The account of this session is signed out, so nothing was started. Sign it in, then try again.";
pub(super) const ACCOUNT_UNCHECKED: &str = "The sign-in of this session's account could not be checked, so nothing was started. Try again.";

const USER_MESSAGES: [&str; 20] = [
    NOT_WAITING,
    SEND_NOW_NOT_OFFERED,
    SEND_NOW_REFUSED,
    NOTHING_SENT,
    TOO_MANY_WAITING,
    RESUME_NOT_STOPPED,
    RESUME_NO_HANDLE,
    RESUME_NO_VENDOR,
    RESUME_UNPROVED,
    RESUME_REQUIRED,
    RESUME_REFUSED_UNPROVED,
    RESUME_NO_CWD,
    CLOSED_WHILE_STARTING,
    ACCOUNT_NOT_CONFIGURED,
    ACCOUNT_REMOVED,
    ACCOUNT_HOME,
    ACCOUNT_CASE,
    ACCOUNT_BORROWED,
    ACCOUNT_SIGNED_OUT,
    ACCOUNT_UNCHECKED,
];

pub(super) fn not_live() -> Failed {
    Failed::new(Code::VendorSessionNotFound, "the vendor session is not live")
}

pub(super) fn turn_not_active() -> Failed {
    Failed::new(Code::VendorTurnNotActive, "no vendor turn is running")
}

pub(super) fn vault_locked() -> Failed {
    Failed::new(Code::VendorVaultLocked, "the vault is locked")
}

pub(super) fn delivery_unknown() -> Failed {
    Failed::new(Code::VendorDeliveryUnknown, "the vendor did not answer and the session was stopped; the message may have been delivered")
}

/// The answer to a command that was handed to the vendor by an attempt whose end is not known.
pub(super) fn claimed_unknown() -> Failed {
    Failed::new(Code::VendorDeliveryUnknown, "an earlier attempt of this command may have been delivered; it is not sent again")
}

/// The answer when the vendor took the message and the host could not record it: an error that
/// invites a resend would deliver it twice.
pub(super) fn unrecorded() -> Failed {
    Failed::new(Code::VendorDeliveryUnknown, "the vendor took the message but it could not be recorded; it is not sent again")
}

pub(super) fn command_conflict() -> Failed {
    Failed::new(Code::VendorCommandConflict, "command_id was already used for a different command")
}

pub(super) fn state_refused() -> Failed {
    Failed::new(Code::VendorSessionState, "the vendor session state does not allow the operation")
}

/// An adapter or store error may quote wire output: only its code survives.
pub(super) fn safe(err: &Error) -> Error {
    Error::new(err.code(), ACTOR_FAILED)
}

/// The public form of an actor, store or adapter failure.
pub(super) fn public(err: &Error) -> Failed {
    match refusal_of(err) {
        Some(Refusal::SessionNotFound) => return not_live(),
        Some(Refusal::VaultLocked) => return vault_locked(),
        _ => {}
    }
    if err.to_string() == fugue_vendor_contract::turn_not_running().to_string() {
        return turn_not_active();
    }
    let code = err.code();
    let wire = code.as_str();
    if wire.starts_with("vendor.") || wire.starts_with("workspace.") {
        return Failed::keep(err);
    }
    match code {
        Code::FailedPrecondition => state_refused(),
        code => Failed::new(code, FAILED),
    }
}

/// What a client is told when the workspace service gave no answer: its own words for files
/// that did not answer in time.
pub(super) fn unread(err: &Unread) -> Failed {
    match err {
        // Nothing was started, so the same command id may try again.
        Unread::Late => Failed { unsent: true, ..Failed::new(Code::DeadlineExceeded, SILENT) },
        Unread::Refused(err) => workspace(err),
    }
}

/// What a client is told of a workspace that gives no directory: the fixed words of the Go
/// host's `publicWorkspaceError`, never the failure's own.
pub(super) fn workspace(err: &WorkspaceError) -> Failed {
    let (code, message) = match err.kind {
        Workspace::NotFound | Workspace::IdInvalid => (Code::WorkspaceNotFound, "workspace was not found"),
        Workspace::AlreadyExists => (Code::WorkspaceAlreadyExists, "workspace already exists"),
        Workspace::ConfigInvalid | Workspace::ConfigTooLarge => (Code::WorkspaceConfigInvalid, "workspace configuration is invalid"),
        Workspace::ConfigChanged => (Code::WorkspaceConfigChanged, "workspace configuration changed since it was reviewed"),
        Workspace::ConfigUnconfirmed => (Code::WorkspaceConfigUnconfirmed, "workspace configuration requires confirmation"),
        Workspace::RootMissing => (Code::WorkspaceRootMissing, "workspace root is missing"),
        Workspace::RootInvalid => (Code::WorkspaceRootInvalid, "workspace root is invalid"),
        Workspace::PathDenied => (Code::WorkspacePathDenied, "workspace path is not allowed"),
        Workspace::OwnershipInvalid => (Code::WorkspaceOwnershipInvalid, "workspace ownership or permissions are invalid"),
        _ => (Code::Internal, "workspace operation failed"),
    };
    let mut failed = Failed::new(code, message);
    if let (Workspace::ConfigInvalid, Some(key)) = (err.kind, &err.key) {
        failed.message = format!("{message} at key {key}");
    }
    failed
}

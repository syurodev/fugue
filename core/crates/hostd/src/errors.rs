//! What a client may see of a failure: the port of `toConnectError` in `internal/hostapi`.
//! A public code keeps its message and carries `fugue.host.v1.ErrorDetail`; a hidden one is
//! `internal` with a generic message and no detail.

use std::error::Error as StdError;

use fugue_platform::errcode::{self, Code};
use fugue_proto::generated::fugue::host::v1::ErrorDetail;
use fugue_rpc::{encode_message, ErrorCode, RpcError};

const ERROR_DETAIL_TYPE_NAME: &str = "fugue.host.v1.ErrorDetail";
/// The longest sentence a refusal carries for the user.
const MAX_USER_MESSAGE_BYTES: usize = 256;

/// The refusal to send for `err`.
pub(crate) fn rpc_error(err: &(dyn StdError + 'static)) -> RpcError {
    refusal(err, ErrorDetail::default())
}

/// [`rpc_error`] with the fields of the detail that only the caller knows.
pub(crate) fn refusal(err: &(dyn StdError + 'static), mut detail: ErrorDetail) -> RpcError {
    let (code, message) = errcode::expose(err);
    if !code.is_public() {
        return RpcError::new(ErrorCode::Internal, message);
    }
    detail.code = code.as_str().to_string();
    // A sentence the caller built into `detail` (it names a file) passes the same filter.
    let preset = std::mem::take(&mut detail.user_message);
    let user_message = errcode::user_message_of(err).map(str::to_owned).unwrap_or(preset);
    if user_message.len() <= MAX_USER_MESSAGE_BYTES && !user_message.chars().any(char::is_control) {
        detail.user_message = user_message;
    }
    RpcError::new(connect_code(code), message).with_proto_detail(ERROR_DETAIL_TYPE_NAME, &encode_message(&detail))
}

/// An id a client sent, as it may reach a log line: only in the shape the host gives ids.
pub(crate) fn logged(name: &str, id: &str) -> String {
    if fugue_platform::ids::is_uuid(id) {
        format!(" {name}={id}")
    } else {
        String::new()
    }
}

/// The transport code of a public code.
#[rustfmt::skip]
fn connect_code(code: Code) -> ErrorCode {
    match code {
        Code::InvalidArgument | Code::InteractionOptionNotOffered | Code::WorkspaceConfigInvalid | Code::WorkspaceRootInvalid | Code::WorkspaceNotText | Code::WorkspaceCreateInvalid | Code::ImageUnsupportedType | Code::VendorInvalidProfile | Code::VendorUnknownCommand | Code::VendorCommandUnavailable | Code::VendorCommandConflict | Code::VendorWorkspaceMismatch | Code::VendorInvalidMode | Code::VendorInvalidEffort | Code::AppStateInvalidDocument | Code::SecretsInvalidName | Code::TasksProposalEditsEmpty | Code::TasksProposalModelRequired | Code::TasksProposalBudgetInvalid | Code::TasksProposalTaskUnknown | Code::TasksProposalRepoInvalid | Code::TasksProposalAddedInvalid | Code::TasksProposalValueInvalid | Code::MemoryContainsSecret | Code::MemoryLanguage | Code::MemoryImportInvalid | Code::WorkitemsInvalidKey | Code::WorkitemsConfigInvalid | Code::SSHInvalidConfig | Code::SSHImportInvalid | Code::SSHKeyFileInvalid | Code::DatabaseInvalidConnection | Code::DatabaseInvalidURL | Code::DatabaseFileInvalid | Code::DatabaseDBNotFound | Code::DatabaseExportPathInvalid | Code::DatabaseExportInvalid | Code::DatabaseInvalidFilter | Code::APIClientInvalid | Code::APIClientUnsupportedProtocol | Code::APIClientContainsSecret | Code::APIClientMissingVariable | Code::APIClientAliasBomb | Code::APIClientUnknownField | Code::APIClientSavePathInvalid | Code::ArgoCDInvalidProfile => ErrorCode::InvalidArgument,
        Code::NotFound | Code::InteractionNotFound | Code::WorkspaceNotFound | Code::WorkspaceRootMissing | Code::WorkspaceFileNotFound | Code::ImageNotFound | Code::ImageRemoteNotInSession | Code::VendorSessionNotFound | Code::TranscriptSessionNotFound | Code::TranscriptItemNotFound | Code::TasksTeamNotFound | Code::TasksTaskNotFound | Code::StoreRecordNotFound | Code::WorkitemsNotFound | Code::LangNoServer | Code::SSHNotFound | Code::SSHKeyFileNotFound | Code::DatabaseNotFound | Code::DatabaseSessionNotFound | Code::DatabaseCursorExpired | Code::APIClientNotFound | Code::APIClientSecretNotFound | Code::ArgoCDNotFound => ErrorCode::NotFound,
        Code::AlreadyExists | Code::WorkspaceAlreadyExists | Code::WorkspaceFileExists | Code::VaultAlreadyConfigured | Code::MemoryLabelTaken | Code::SSHNameTaken | Code::DatabaseNameTaken | Code::DatabaseExportExists | Code::APIClientDuplicateID | Code::ArgoCDNameTaken => ErrorCode::AlreadyExists,
        Code::FailedPrecondition | Code::UnsupportedVersion | Code::InteractionAlreadyAnswered | Code::InteractionStaleIncarnation | Code::WorkspaceConfigChanged | Code::WorkspaceFileChanged | Code::WorkspaceConfigUnconfirmed | Code::VendorUnsupported | Code::VendorModeUnsupported | Code::VendorEffortUnsupported | Code::VendorSessionState | Code::VendorTurnNotActive | Code::VendorDeliveryUnknown | Code::VendorVaultLocked | Code::TranscriptItemNotOpenable | Code::VaultNotConfigured | Code::AppStateRevisionConflict | Code::TasksTeamEnded | Code::TasksTaskNotUnknown | Code::TasksTaskNotDone | Code::TasksTaskNotRunning | Code::TasksTaskNotRestartable | Code::TasksRevisionConflict | Code::TasksProposalNotPending | Code::TasksProposalChoiceNotOffered | Code::MemoryRevisionConflict | Code::MemoryImportStale | Code::WorkitemsRevisionConflict | Code::WorkitemsRootNotInWorkspace | Code::LangConsentRequired | Code::SSHHostKeyUnknown | Code::SSHHostKeyChanged | Code::SSHHostKeyRevoked | Code::SSHKeyUnlockRequired | Code::SSHPasswordRequired | Code::DatabasePasswordRequired | Code::DatabasePasswordExpired | Code::DatabaseConnectionChanged | Code::DatabaseWarningRequired | Code::DatabaseSessionBusy | Code::DatabaseQueryFailed | Code::DatabaseAgentRefused | Code::APIClientUnsupportedSchema | Code::APIClientVaultLocked | Code::APIClientConflict | Code::APIClientSecretBindingUnapproved | Code::APIClientTooManyRedirects | Code::APIClientDecompressionBomb | Code::ArgoCDAuthRequired | Code::ArgoCDModeUnsupported | Code::ArgoCDClientError => ErrorCode::FailedPrecondition,
        Code::FrameTooLarge | Code::InteractionTextTooLarge | Code::WorkspaceConfigTooLarge | Code::WorkspaceFileTooLarge | Code::ImageTooLarge | Code::ImageRemoteRateLimited | Code::VendorCapacity | Code::VaultRateLimited | Code::AppStateTooLarge | Code::AppStateTooManyWindows | Code::TasksSendRateLimited | Code::TasksPostTooLarge | Code::TasksProposalTooLarge | Code::SecretsValueTooLarge | Code::SecretsLimitExceeded | Code::MemoryTooLarge | Code::MemoryRateLimited | Code::MemoryLimitReached | Code::SSHForwardLimit | Code::DatabaseSessionLimit | Code::DatabaseSQLTooLarge | Code::DatabaseExportTooLarge | Code::VendorAttachmentTooLarge | Code::DatabaseAgentRateLimited | Code::APIClientLimitExceeded | Code::ArgoCDRateLimited => ErrorCode::ResourceExhausted,
        Code::PermissionDenied | Code::WorkspacePathDenied | Code::WorkspacePathOutsideRoot | Code::ImagePathNotAllowed | Code::ImageRemoteBlocked | Code::WorkspaceFileReadOnly | Code::WorkspaceOwnershipInvalid | Code::VaultInvalidPassphrase | Code::SSHAuthFailed | Code::DatabaseAuthFailed | Code::DatabaseExportGrantInvalid | Code::DatabaseAgentDenied | Code::APIClientEgressBlocked | Code::APIClientSaveGrantInvalid | Code::ArgoCDAuthFailed | Code::ArgoCDRedirectBlocked => ErrorCode::PermissionDenied,
        Code::Unavailable | Code::ImageRemoteFailed | Code::LangServerFailed | Code::SSHConnectFailed | Code::DatabaseTLSFailed | Code::DatabaseTunnelFailed | Code::DatabaseUnreachable | Code::APIClientDNSFailed | Code::APIClientConnectFailed | Code::APIClientTLSFailed | Code::ArgoCDTLSFailed | Code::ArgoCDConnectFailed | Code::ArgoCDRequestFailed | Code::ArgoCDServerError => ErrorCode::Unavailable,
        Code::Canceled | Code::APIClientCanceled => ErrorCode::Canceled,
        Code::DeadlineExceeded | Code::LangTimeout | Code::DatabaseTimeout | Code::APIClientTimeout | Code::ArgoCDTimeout => ErrorCode::DeadlineExceeded,
        _ => ErrorCode::Internal,
    }
}

#[cfg(test)]
#[path = "tests/errors.rs"]
mod tests;
#[cfg(test)]
pub(crate) use tests::reason;

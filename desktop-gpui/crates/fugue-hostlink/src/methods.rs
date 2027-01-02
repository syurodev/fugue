//! Typed descriptors of the methods the app calls: a path with its request and response types, and the
//! call kind in the type. They are the only place a path string reaches a call, so a module's wrapper
//! names a descriptor and never a string. A method needs a row in `allowlist.rs` as well; the gate there
//! refuses a descriptor without one.

use std::marker::PhantomData;

use super::allowlist::{
    ANSWER, AUTHENTICATE_SESSION_MCP, BACKGROUND_SESSION_TASK, BROWSE_TABLE, CANCEL_LOGIN, CANCEL_QUERY, CANCEL_QUEUED_PROMPTS,
    CANCEL_SESSION_QUEUED, CHECK_ACCOUNTS, CHECK_ATTACHMENTS, CLOSE_SESSION, CONFIRM_WORKSPACE_CONFIG, COUNT_ROWS, DB_CLOSE_SESSION,
    DELETE_CONNECTION, DELETE_SECRET, DESCRIBE_TABLE, DUPLICATE_CONNECTION, FETCH_PAGE, FIND_WORKSPACE_FILES, GET_COMMAND_MENU,
    GET_COMPOSER_STATE, GET_CONNECTION, GET_CONTEXT_USAGE, GET_DRAFT_COMPOSER, GET_EFFECTIVE_CONFIG, GET_PREFERENCES,
    GET_SESSION_MCP_STATUS, GET_WORKSPACE, HELLO, HOST_STATUS, INTERRUPT, LIST_ACCOUNTS, LIST_CONNECTIONS, LIST_DATABASES, LIST_OBJECTS,
    LIST_PENDING, LIST_SCHEMAS, LIST_SECRETS, LIST_SESSION_PULLS, LIST_SESSION_TREE, LIST_SSH_CONFIGS, LIST_WINDOWS, LIST_WORKSPACES,
    LIST_WORKSPACE_DIR, OPEN_SESSION, PARSE_CONNECTION_URL, PROVIDE_PASSWORD, PUT_PREFERENCES, PUT_SECRET, PUT_WINDOW, QUEUE_PROMPT,
    READ_LOCAL_FILE, READ_LOCAL_IMAGE, READ_MESSAGE_ATTACHMENT, READ_REMOTE_IMAGE, RECONNECT_SESSION_MCP, REFRESH_SCHEMA,
    REJECT_WORKSPACE_CONFIG, RESUME_SESSION, SAVE_CONNECTION, SEND, SEND_WAITING_NOW, SET_OPEN_FILES, SET_SESSION_EFFORT, SET_SESSION_MODE,
    SET_SESSION_MODEL, START_LOGIN, START_SESSION, STEER, STOP_SESSION_TASK, SUBMIT_LOGIN_CODE, SUBMIT_SESSION_MCP_OAUTH_CALLBACK,
    SUBSCRIBE, TEST_CONNECTION, TOGGLE_SESSION_MCP, TRANSCRIPT_ITEM, TRANSCRIPT_ITEM_DETAIL, TRANSCRIPT_ROWS, TRANSCRIPT_SUBAGENTS,
    TRANSCRIPT_SUBAGENT_ROWS, UPDATE_WORKSPACE_CONFIG, VALIDATE_CONFIG, VAULT_GET_STATUS, VAULT_LOCK, VAULT_SETUP, VAULT_UNLOCK,
    VAULT_UNLOCK_WITH_RECOVERY,
};
use super::allowlist::{GET_UI_REQUEST, MUTE_UI_SESSION, WATCH_UI};
use super::pb::accounts::{
    CancelLoginRequest, CancelLoginResponse, CheckAccountsRequest, CheckAccountsResponse, ListAccountsRequest, ListAccountsResponse,
    StartLoginRequest, StartLoginResponse, SubmitLoginCodeRequest, SubmitLoginCodeResponse,
};
use super::pb::appstate::{
    GetPreferencesRequest, GetPreferencesResponse, ListWindowsRequest, ListWindowsResponse, PutPreferencesRequest, PutPreferencesResponse,
    PutWindowRequest, PutWindowResponse,
};
use super::pb::host::{HelloRequest, HelloResponse, HostStatusRequest, HostStatusResponse, SubscribeRequest, SubscribeResponse};
use super::pb::interaction::{AnswerRequest, AnswerResponse, ListPendingRequest, ListPendingResponse};
use super::pb::pulls::{ListSessionPullsRequest, ListSessionPullsResponse};
use super::pb::secrets::{
    DeleteSecretRequest, DeleteSecretResponse, ListSecretsRequest, ListSecretsResponse, PutSecretRequest, PutSecretResponse,
};
use super::pb::transcript::{
    ReadMessageAttachmentRequest, ReadMessageAttachmentResponse, ReadRemoteImageRequest, ReadRemoteImageResponse,
    TranscriptItemDetailRequest, TranscriptItemDetailResponse, TranscriptItemRequest, TranscriptItemResponse, TranscriptRowsRequest,
    TranscriptRowsResponse, TranscriptSubagentRowsRequest, TranscriptSubagentRowsResponse, TranscriptSubagentsRequest,
    TranscriptSubagentsResponse,
};
use super::pb::uiactions::{
    GetRequestRequest, GetRequestResponse, MuteUiSessionRequest, MuteUiSessionResponse, WatchRequest, WatchResponse,
};
use super::pb::vault::{
    GetStatusRequest, GetStatusResponse, LockRequest, LockResponse, SetupRequest, SetupResponse, UnlockRequest, UnlockResponse,
    UnlockWithRecoveryRequest, UnlockWithRecoveryResponse,
};
use super::pb::vendors::{
    AuthenticateSessionMcpRequest, AuthenticateSessionMcpResponse, BackgroundSessionTaskRequest, BackgroundSessionTaskResponse,
    CancelQueuedPromptsRequest, CancelQueuedPromptsResponse, CancelSessionQueuedRequest, CancelSessionQueuedResponse,
    CheckAttachmentsRequest, CheckAttachmentsResponse, CloseSessionRequest, CloseSessionResponse, GetCommandMenuRequest,
    GetCommandMenuResponse, GetComposerStateRequest, GetComposerStateResponse, GetContextUsageRequest, GetContextUsageResponse,
    GetDraftComposerRequest, GetDraftComposerResponse, GetSessionMcpStatusRequest, GetSessionMcpStatusResponse, InterruptRequest,
    InterruptResponse, ListSessionTreeRequest, ListSessionTreeResponse, QueuePromptRequest, QueuePromptResponse,
    ReconnectSessionMcpRequest, ReconnectSessionMcpResponse, ResumeSessionRequest, ResumeSessionResponse, SendRequest, SendResponse,
    SendWaitingNowRequest, SendWaitingNowResponse, SetSessionEffortRequest, SetSessionEffortResponse, SetSessionModeRequest,
    SetSessionModeResponse, SetSessionModelRequest, SetSessionModelResponse, StartSessionRequest, StartSessionResponse, SteerRequest,
    SteerResponse, StopSessionTaskRequest, StopSessionTaskResponse, SubmitSessionMcpOAuthCallbackRequest,
    SubmitSessionMcpOAuthCallbackResponse, ToggleSessionMcpRequest, ToggleSessionMcpResponse,
};
use super::pb::workspace::{
    ConfirmWorkspaceConfigRequest, ConfirmWorkspaceConfigResponse, FindWorkspaceFilesRequest, FindWorkspaceFilesResponse,
    GetEffectiveConfigRequest, GetEffectiveConfigResponse, GetWorkspaceRequest, GetWorkspaceResponse, ListWorkspaceDirRequest,
    ListWorkspaceDirResponse, ListWorkspacesRequest, ListWorkspacesResponse, ReadLocalFileRequest, ReadLocalFileResponse,
    ReadLocalImageRequest, ReadLocalImageResponse, RejectWorkspaceConfigRequest, RejectWorkspaceConfigResponse, SetOpenFilesRequest,
    SetOpenFilesResponse, UpdateWorkspaceConfigRequest, UpdateWorkspaceConfigResponse, ValidateConfigRequest, ValidateConfigResponse,
};

use super::pb::database::{
    BrowseTableRequest, BrowseTableResponse, CancelQueryRequest, CancelQueryResponse, CloseSessionRequest as DbCloseSessionRequest,
    CloseSessionResponse as DbCloseSessionResponse, CountRowsRequest, CountRowsResponse, DeleteConnectionRequest, DeleteConnectionResponse,
    DescribeTableRequest, DescribeTableResponse, DuplicateConnectionRequest, DuplicateConnectionResponse, FetchPageRequest,
    FetchPageResponse, GetConnectionRequest, GetConnectionResponse, ListConnectionsRequest, ListConnectionsResponse, ListDatabasesRequest,
    ListDatabasesResponse, ListObjectsRequest, ListObjectsResponse, ListSchemasRequest, ListSchemasResponse, OpenSessionRequest,
    OpenSessionResponse, ParseConnectionUrlRequest, ParseConnectionUrlResponse, ProvidePasswordRequest, ProvidePasswordResponse,
    RefreshSchemaRequest, RefreshSchemaResponse, SaveConnectionRequest, SaveConnectionResponse, TestConnectionRequest,
    TestConnectionResponse,
};
use super::pb::ssh;

/// A unary method.
pub struct Unary<Req, Res> {
    pub(crate) path: &'static str,
    _types: PhantomData<fn(Req) -> Res>,
}

/// A server-stream method.
pub struct Stream<Req, Res> {
    pub(crate) path: &'static str,
    _types: PhantomData<fn(Req) -> Res>,
}

impl<Req, Res> Unary<Req, Res> {
    const fn new(path: &'static str) -> Self {
        Self { path, _types: PhantomData }
    }
}

impl<Req, Res> Stream<Req, Res> {
    const fn new(path: &'static str) -> Self {
        Self { path, _types: PhantomData }
    }
}

pub(crate) const HELLO_RPC: Unary<HelloRequest, HelloResponse> = Unary::new(HELLO);
pub const HOST_STATUS_RPC: Unary<HostStatusRequest, HostStatusResponse> = Unary::new(HOST_STATUS);
pub const SUBSCRIBE_RPC: Stream<SubscribeRequest, SubscribeResponse> = Stream::new(SUBSCRIBE);
pub const LIST_SESSION_TREE_RPC: Unary<ListSessionTreeRequest, ListSessionTreeResponse> = Unary::new(LIST_SESSION_TREE);
pub const LIST_SESSION_PULLS_RPC: Unary<ListSessionPullsRequest, ListSessionPullsResponse> = Unary::new(LIST_SESSION_PULLS);
pub const START_SESSION_RPC: Unary<StartSessionRequest, StartSessionResponse> = Unary::new(START_SESSION);
pub const SEND_RPC: Unary<SendRequest, SendResponse> = Unary::new(SEND);
pub const STEER_RPC: Unary<SteerRequest, SteerResponse> = Unary::new(STEER);
pub const INTERRUPT_RPC: Unary<InterruptRequest, InterruptResponse> = Unary::new(INTERRUPT);
pub const BACKGROUND_SESSION_TASK_RPC: Unary<BackgroundSessionTaskRequest, BackgroundSessionTaskResponse> =
    Unary::new(BACKGROUND_SESSION_TASK);
pub const STOP_SESSION_TASK_RPC: Unary<StopSessionTaskRequest, StopSessionTaskResponse> = Unary::new(STOP_SESSION_TASK);
pub const RESUME_SESSION_RPC: Unary<ResumeSessionRequest, ResumeSessionResponse> = Unary::new(RESUME_SESSION);
pub const CLOSE_SESSION_RPC: Unary<CloseSessionRequest, CloseSessionResponse> = Unary::new(CLOSE_SESSION);
pub const SET_SESSION_MODE_RPC: Unary<SetSessionModeRequest, SetSessionModeResponse> = Unary::new(SET_SESSION_MODE);
pub const SET_SESSION_MODEL_RPC: Unary<SetSessionModelRequest, SetSessionModelResponse> = Unary::new(SET_SESSION_MODEL);
pub const SET_SESSION_EFFORT_RPC: Unary<SetSessionEffortRequest, SetSessionEffortResponse> = Unary::new(SET_SESSION_EFFORT);
pub const CHECK_ATTACHMENTS_RPC: Unary<CheckAttachmentsRequest, CheckAttachmentsResponse> = Unary::new(CHECK_ATTACHMENTS);
pub const QUEUE_PROMPT_RPC: Unary<QueuePromptRequest, QueuePromptResponse> = Unary::new(QUEUE_PROMPT);
pub const CANCEL_QUEUED_PROMPTS_RPC: Unary<CancelQueuedPromptsRequest, CancelQueuedPromptsResponse> = Unary::new(CANCEL_QUEUED_PROMPTS);
pub const CANCEL_SESSION_QUEUED_RPC: Unary<CancelSessionQueuedRequest, CancelSessionQueuedResponse> = Unary::new(CANCEL_SESSION_QUEUED);
pub const SEND_WAITING_NOW_RPC: Unary<SendWaitingNowRequest, SendWaitingNowResponse> = Unary::new(SEND_WAITING_NOW);
pub const GET_DRAFT_COMPOSER_RPC: Unary<GetDraftComposerRequest, GetDraftComposerResponse> = Unary::new(GET_DRAFT_COMPOSER);
pub const GET_COMMAND_MENU_RPC: Unary<GetCommandMenuRequest, GetCommandMenuResponse> = Unary::new(GET_COMMAND_MENU);
pub const LIST_WORKSPACE_DIR_RPC: Unary<ListWorkspaceDirRequest, ListWorkspaceDirResponse> = Unary::new(LIST_WORKSPACE_DIR);
pub const FIND_WORKSPACE_FILES_RPC: Unary<FindWorkspaceFilesRequest, FindWorkspaceFilesResponse> = Unary::new(FIND_WORKSPACE_FILES);
pub const GET_COMPOSER_STATE_RPC: Unary<GetComposerStateRequest, GetComposerStateResponse> = Unary::new(GET_COMPOSER_STATE);
pub const GET_CONTEXT_USAGE_RPC: Unary<GetContextUsageRequest, GetContextUsageResponse> = Unary::new(GET_CONTEXT_USAGE);
pub const GET_SESSION_MCP_STATUS_RPC: Unary<GetSessionMcpStatusRequest, GetSessionMcpStatusResponse> = Unary::new(GET_SESSION_MCP_STATUS);
pub const RECONNECT_SESSION_MCP_RPC: Unary<ReconnectSessionMcpRequest, ReconnectSessionMcpResponse> = Unary::new(RECONNECT_SESSION_MCP);
pub const TOGGLE_SESSION_MCP_RPC: Unary<ToggleSessionMcpRequest, ToggleSessionMcpResponse> = Unary::new(TOGGLE_SESSION_MCP);
pub const AUTHENTICATE_SESSION_MCP_RPC: Unary<AuthenticateSessionMcpRequest, AuthenticateSessionMcpResponse> =
    Unary::new(AUTHENTICATE_SESSION_MCP);
pub const SUBMIT_SESSION_MCP_OAUTH_CALLBACK_RPC: Unary<SubmitSessionMcpOAuthCallbackRequest, SubmitSessionMcpOAuthCallbackResponse> =
    Unary::new(SUBMIT_SESSION_MCP_OAUTH_CALLBACK);
pub const LIST_WORKSPACES_RPC: Unary<ListWorkspacesRequest, ListWorkspacesResponse> = Unary::new(LIST_WORKSPACES);
pub const TRANSCRIPT_ROWS_RPC: Unary<TranscriptRowsRequest, TranscriptRowsResponse> = Unary::new(TRANSCRIPT_ROWS);
pub const TRANSCRIPT_ITEM_RPC: Unary<TranscriptItemRequest, TranscriptItemResponse> = Unary::new(TRANSCRIPT_ITEM);
pub const TRANSCRIPT_ITEM_DETAIL_RPC: Unary<TranscriptItemDetailRequest, TranscriptItemDetailResponse> = Unary::new(TRANSCRIPT_ITEM_DETAIL);
pub const TRANSCRIPT_SUBAGENTS_RPC: Unary<TranscriptSubagentsRequest, TranscriptSubagentsResponse> = Unary::new(TRANSCRIPT_SUBAGENTS);
pub const TRANSCRIPT_SUBAGENT_ROWS_RPC: Unary<TranscriptSubagentRowsRequest, TranscriptSubagentRowsResponse> =
    Unary::new(TRANSCRIPT_SUBAGENT_ROWS);
pub const READ_LOCAL_FILE_RPC: Unary<ReadLocalFileRequest, ReadLocalFileResponse> = Unary::new(READ_LOCAL_FILE);
pub const SET_OPEN_FILES_RPC: Unary<SetOpenFilesRequest, SetOpenFilesResponse> = Unary::new(SET_OPEN_FILES);
pub const READ_LOCAL_IMAGE_RPC: Unary<ReadLocalImageRequest, ReadLocalImageResponse> = Unary::new(READ_LOCAL_IMAGE);
pub const READ_REMOTE_IMAGE_RPC: Unary<ReadRemoteImageRequest, ReadRemoteImageResponse> = Unary::new(READ_REMOTE_IMAGE);
pub const READ_MESSAGE_ATTACHMENT_RPC: Unary<ReadMessageAttachmentRequest, ReadMessageAttachmentResponse> =
    Unary::new(READ_MESSAGE_ATTACHMENT);
pub const LIST_ACCOUNTS_RPC: Unary<ListAccountsRequest, ListAccountsResponse> = Unary::new(LIST_ACCOUNTS);
pub const CHECK_ACCOUNTS_RPC: Unary<CheckAccountsRequest, CheckAccountsResponse> = Unary::new(CHECK_ACCOUNTS);
pub const START_LOGIN_RPC: Unary<StartLoginRequest, StartLoginResponse> = Unary::new(START_LOGIN);
pub const CANCEL_LOGIN_RPC: Unary<CancelLoginRequest, CancelLoginResponse> = Unary::new(CANCEL_LOGIN);
pub const SUBMIT_LOGIN_CODE_RPC: Unary<SubmitLoginCodeRequest, SubmitLoginCodeResponse> = Unary::new(SUBMIT_LOGIN_CODE);
pub const VAULT_GET_STATUS_RPC: Unary<GetStatusRequest, GetStatusResponse> = Unary::new(VAULT_GET_STATUS);
pub const VAULT_SETUP_RPC: Unary<SetupRequest, SetupResponse> = Unary::new(VAULT_SETUP);
pub const VAULT_UNLOCK_RPC: Unary<UnlockRequest, UnlockResponse> = Unary::new(VAULT_UNLOCK);
pub const VAULT_UNLOCK_WITH_RECOVERY_RPC: Unary<UnlockWithRecoveryRequest, UnlockWithRecoveryResponse> =
    Unary::new(VAULT_UNLOCK_WITH_RECOVERY);
pub const VAULT_LOCK_RPC: Unary<LockRequest, LockResponse> = Unary::new(VAULT_LOCK);
pub const LIST_SECRETS_RPC: Unary<ListSecretsRequest, ListSecretsResponse> = Unary::new(LIST_SECRETS);
pub const PUT_SECRET_RPC: Unary<PutSecretRequest, PutSecretResponse> = Unary::new(PUT_SECRET);
pub const DELETE_SECRET_RPC: Unary<DeleteSecretRequest, DeleteSecretResponse> = Unary::new(DELETE_SECRET);
pub const LIST_CONNECTIONS_RPC: Unary<ListConnectionsRequest, ListConnectionsResponse> = Unary::new(LIST_CONNECTIONS);
pub const GET_CONNECTION_RPC: Unary<GetConnectionRequest, GetConnectionResponse> = Unary::new(GET_CONNECTION);
pub const SAVE_CONNECTION_RPC: Unary<SaveConnectionRequest, SaveConnectionResponse> = Unary::new(SAVE_CONNECTION);
pub const DELETE_CONNECTION_RPC: Unary<DeleteConnectionRequest, DeleteConnectionResponse> = Unary::new(DELETE_CONNECTION);
pub const DUPLICATE_CONNECTION_RPC: Unary<DuplicateConnectionRequest, DuplicateConnectionResponse> = Unary::new(DUPLICATE_CONNECTION);
pub const PARSE_CONNECTION_URL_RPC: Unary<ParseConnectionUrlRequest, ParseConnectionUrlResponse> = Unary::new(PARSE_CONNECTION_URL);
pub const TEST_CONNECTION_RPC: Stream<TestConnectionRequest, TestConnectionResponse> = Stream::new(TEST_CONNECTION);
pub const PROVIDE_PASSWORD_RPC: Unary<ProvidePasswordRequest, ProvidePasswordResponse> = Unary::new(PROVIDE_PASSWORD);
pub const LIST_DATABASES_RPC: Unary<ListDatabasesRequest, ListDatabasesResponse> = Unary::new(LIST_DATABASES);
pub const LIST_SCHEMAS_RPC: Unary<ListSchemasRequest, ListSchemasResponse> = Unary::new(LIST_SCHEMAS);
pub const LIST_OBJECTS_RPC: Unary<ListObjectsRequest, ListObjectsResponse> = Unary::new(LIST_OBJECTS);
pub const DESCRIBE_TABLE_RPC: Unary<DescribeTableRequest, DescribeTableResponse> = Unary::new(DESCRIBE_TABLE);
pub const REFRESH_SCHEMA_RPC: Unary<RefreshSchemaRequest, RefreshSchemaResponse> = Unary::new(REFRESH_SCHEMA);
pub const OPEN_SESSION_RPC: Unary<OpenSessionRequest, OpenSessionResponse> = Unary::new(OPEN_SESSION);
pub const DB_CLOSE_SESSION_RPC: Unary<DbCloseSessionRequest, DbCloseSessionResponse> = Unary::new(DB_CLOSE_SESSION);
pub const BROWSE_TABLE_RPC: Unary<BrowseTableRequest, BrowseTableResponse> = Unary::new(BROWSE_TABLE);
pub const FETCH_PAGE_RPC: Unary<FetchPageRequest, FetchPageResponse> = Unary::new(FETCH_PAGE);
pub const COUNT_ROWS_RPC: Unary<CountRowsRequest, CountRowsResponse> = Unary::new(COUNT_ROWS);
pub const CANCEL_QUERY_RPC: Unary<CancelQueryRequest, CancelQueryResponse> = Unary::new(CANCEL_QUERY);
pub const LIST_SSH_CONFIGS_RPC: Unary<ssh::ListRequest, ssh::ListResponse> = Unary::new(LIST_SSH_CONFIGS);
pub const LIST_PENDING_RPC: Unary<ListPendingRequest, ListPendingResponse> = Unary::new(LIST_PENDING);
pub const ANSWER_RPC: Unary<AnswerRequest, AnswerResponse> = Unary::new(ANSWER);
pub const GET_PREFERENCES_RPC: Unary<GetPreferencesRequest, GetPreferencesResponse> = Unary::new(GET_PREFERENCES);
pub const PUT_PREFERENCES_RPC: Unary<PutPreferencesRequest, PutPreferencesResponse> = Unary::new(PUT_PREFERENCES);
pub const LIST_WINDOWS_RPC: Unary<ListWindowsRequest, ListWindowsResponse> = Unary::new(LIST_WINDOWS);
pub const PUT_WINDOW_RPC: Unary<PutWindowRequest, PutWindowResponse> = Unary::new(PUT_WINDOW);
pub const GET_WORKSPACE_RPC: Unary<GetWorkspaceRequest, GetWorkspaceResponse> = Unary::new(GET_WORKSPACE);
pub const GET_EFFECTIVE_CONFIG_RPC: Unary<GetEffectiveConfigRequest, GetEffectiveConfigResponse> = Unary::new(GET_EFFECTIVE_CONFIG);
pub const VALIDATE_CONFIG_RPC: Unary<ValidateConfigRequest, ValidateConfigResponse> = Unary::new(VALIDATE_CONFIG);
pub const UPDATE_WORKSPACE_CONFIG_RPC: Unary<UpdateWorkspaceConfigRequest, UpdateWorkspaceConfigResponse> =
    Unary::new(UPDATE_WORKSPACE_CONFIG);
pub const CONFIRM_WORKSPACE_CONFIG_RPC: Unary<ConfirmWorkspaceConfigRequest, ConfirmWorkspaceConfigResponse> =
    Unary::new(CONFIRM_WORKSPACE_CONFIG);
pub const REJECT_WORKSPACE_CONFIG_RPC: Unary<RejectWorkspaceConfigRequest, RejectWorkspaceConfigResponse> =
    Unary::new(REJECT_WORKSPACE_CONFIG);
pub const WATCH_UI_RPC: Stream<WatchRequest, WatchResponse> = Stream::new(WATCH_UI);
pub const GET_UI_REQUEST_RPC: Unary<GetRequestRequest, GetRequestResponse> = Unary::new(GET_UI_REQUEST);
pub const MUTE_UI_SESSION_RPC: Unary<MuteUiSessionRequest, MuteUiSessionResponse> = Unary::new(MUTE_UI_SESSION);

#[cfg(test)]
mod tests {
    use super::super::allowlist::{check, CallKind, HANDSHAKE, ROWS};
    use super::*;

    #[test]
    fn the_hello_descriptor_is_the_handshake_row_and_not_a_listed_one() {
        assert_eq!(HELLO_RPC.path, HANDSHAKE.path);
        assert_eq!(HELLO_RPC.path, HELLO);
        assert!(ROWS.iter().all(|row| row.path != HELLO));
    }

    #[test]
    fn every_descriptor_passes_the_gate_under_its_own_kind() {
        for path in [
            HELLO_RPC.path,
            HOST_STATUS_RPC.path,
            LIST_SESSION_TREE_RPC.path,
            LIST_SESSION_PULLS_RPC.path,
            LIST_WORKSPACES_RPC.path,
            GET_CONTEXT_USAGE_RPC.path,
            GET_SESSION_MCP_STATUS_RPC.path,
            RECONNECT_SESSION_MCP_RPC.path,
            TOGGLE_SESSION_MCP_RPC.path,
            AUTHENTICATE_SESSION_MCP_RPC.path,
            SUBMIT_SESSION_MCP_OAUTH_CALLBACK_RPC.path,
            START_SESSION_RPC.path,
            SEND_RPC.path,
            STEER_RPC.path,
            INTERRUPT_RPC.path,
            BACKGROUND_SESSION_TASK_RPC.path,
            STOP_SESSION_TASK_RPC.path,
            SET_SESSION_MODE_RPC.path,
            SET_SESSION_MODEL_RPC.path,
            SET_SESSION_EFFORT_RPC.path,
            CANCEL_SESSION_QUEUED_RPC.path,
            SEND_WAITING_NOW_RPC.path,
            QUEUE_PROMPT_RPC.path,
            CANCEL_QUEUED_PROMPTS_RPC.path,
            GET_DRAFT_COMPOSER_RPC.path,
            GET_COMPOSER_STATE_RPC.path,
            TRANSCRIPT_ROWS_RPC.path,
            TRANSCRIPT_ITEM_RPC.path,
            TRANSCRIPT_ITEM_DETAIL_RPC.path,
            TRANSCRIPT_SUBAGENTS_RPC.path,
            TRANSCRIPT_SUBAGENT_ROWS_RPC.path,
            READ_LOCAL_FILE_RPC.path,
            SET_OPEN_FILES_RPC.path,
            READ_LOCAL_IMAGE_RPC.path,
            READ_REMOTE_IMAGE_RPC.path,
            READ_MESSAGE_ATTACHMENT_RPC.path,
            LIST_ACCOUNTS_RPC.path,
            CHECK_ACCOUNTS_RPC.path,
            START_LOGIN_RPC.path,
            CANCEL_LOGIN_RPC.path,
            SUBMIT_LOGIN_CODE_RPC.path,
            VAULT_GET_STATUS_RPC.path,
            VAULT_SETUP_RPC.path,
            VAULT_UNLOCK_RPC.path,
            VAULT_UNLOCK_WITH_RECOVERY_RPC.path,
            VAULT_LOCK_RPC.path,
            LIST_SECRETS_RPC.path,
            PUT_SECRET_RPC.path,
            DELETE_SECRET_RPC.path,
            LIST_PENDING_RPC.path,
            ANSWER_RPC.path,
            GET_PREFERENCES_RPC.path,
            PUT_PREFERENCES_RPC.path,
            LIST_WINDOWS_RPC.path,
            PUT_WINDOW_RPC.path,
            GET_WORKSPACE_RPC.path,
            GET_EFFECTIVE_CONFIG_RPC.path,
            VALIDATE_CONFIG_RPC.path,
            UPDATE_WORKSPACE_CONFIG_RPC.path,
            CONFIRM_WORKSPACE_CONFIG_RPC.path,
            REJECT_WORKSPACE_CONFIG_RPC.path,
            LIST_CONNECTIONS_RPC.path,
            GET_CONNECTION_RPC.path,
            SAVE_CONNECTION_RPC.path,
            DELETE_CONNECTION_RPC.path,
            DUPLICATE_CONNECTION_RPC.path,
            PARSE_CONNECTION_URL_RPC.path,
            PROVIDE_PASSWORD_RPC.path,
            LIST_DATABASES_RPC.path,
            LIST_SCHEMAS_RPC.path,
            LIST_OBJECTS_RPC.path,
            DESCRIBE_TABLE_RPC.path,
            REFRESH_SCHEMA_RPC.path,
            OPEN_SESSION_RPC.path,
            DB_CLOSE_SESSION_RPC.path,
            BROWSE_TABLE_RPC.path,
            FETCH_PAGE_RPC.path,
            COUNT_ROWS_RPC.path,
            CANCEL_QUERY_RPC.path,
            LIST_SSH_CONFIGS_RPC.path,
            GET_UI_REQUEST_RPC.path,
            MUTE_UI_SESSION_RPC.path,
        ] {
            assert!(check(path, CallKind::Unary, 0).is_ok(), "{path}");
        }
        assert!(check(SUBSCRIBE_RPC.path, CallKind::ServerStream, 0).is_ok());
        assert!(check(TEST_CONNECTION_RPC.path, CallKind::ServerStream, 0).is_ok());
        assert!(check(WATCH_UI_RPC.path, CallKind::ServerStream, 0).is_ok());
    }
}

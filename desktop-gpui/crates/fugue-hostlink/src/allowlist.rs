//! The RPC paths the app may call. The transport
//! refuses everything else before it builds a request, so a write RPC cannot be sent by mistake.
//!
//! Each row keeps the call kind and the largest request body, in bytes, for its method. A module ticket
//! adds its own rows here and nothing else: the typed descriptor for the method lives in `methods.rs`.
//!
//! Every row must name a method the proto files declare, with the call kind the proto gives it (unary or
//! server stream): the structure test in `internal/arch/gpui_allowlist_test.go` reads the `ROWS` table below
//! and checks it. Keep one row per line, in the form `row(PATH_CONSTANT, CallKind::..., bytes)`, so that
//! test can read it.

use super::error::LinkError;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallKind {
    Unary,
    ServerStream,
}

pub const HELLO: &str = "/fugue.host.v1.HostService/Hello";
pub const HOST_STATUS: &str = "/fugue.host.v1.HostService/HostStatus";
pub const SUBSCRIBE: &str = "/fugue.host.v1.HostService/Subscribe";
pub const LIST_SESSION_TREE: &str = "/fugue.vendors.v1.VendorService/ListSessionTree";
pub const START_SESSION: &str = "/fugue.vendors.v1.VendorService/StartSession";
pub const SEND: &str = "/fugue.vendors.v1.VendorService/Send";
pub const STEER: &str = "/fugue.vendors.v1.VendorService/Steer";
pub const INTERRUPT: &str = "/fugue.vendors.v1.VendorService/Interrupt";
pub const SET_SESSION_MODE: &str = "/fugue.vendors.v1.VendorService/SetSessionMode";
pub const SET_SESSION_MODEL: &str = "/fugue.vendors.v1.VendorService/SetSessionModel";
pub const CANCEL_SESSION_QUEUED: &str = "/fugue.vendors.v1.VendorService/CancelSessionQueued";
pub const QUEUE_PROMPT: &str = "/fugue.vendors.v1.VendorService/QueuePrompt";
pub const CANCEL_QUEUED_PROMPTS: &str = "/fugue.vendors.v1.VendorService/CancelQueuedPrompts";
pub const GET_DRAFT_COMPOSER: &str = "/fugue.vendors.v1.ComposerService/GetDraftComposer";
pub const GET_COMPOSER_STATE: &str = "/fugue.vendors.v1.ComposerService/GetComposerState";
pub const LIST_WORKSPACES: &str = "/fugue.workspace.v1.WorkspaceService/ListWorkspaces";
pub const TRANSCRIPT_ROWS: &str = "/fugue.transcript.v1.TranscriptService/TranscriptRows";
pub const TRANSCRIPT_ITEM: &str = "/fugue.transcript.v1.TranscriptService/TranscriptItem";
pub const LIST_ACCOUNTS: &str = "/fugue.accounts.v1.AccountService/ListAccounts";
pub const CHECK_ACCOUNTS: &str = "/fugue.accounts.v1.AccountService/CheckAccounts";
pub const START_LOGIN: &str = "/fugue.accounts.v1.AccountService/StartLogin";
pub const CANCEL_LOGIN: &str = "/fugue.accounts.v1.AccountService/CancelLogin";
pub const SUBMIT_LOGIN_CODE: &str = "/fugue.accounts.v1.AccountService/SubmitLoginCode";
pub const VAULT_GET_STATUS: &str = "/fugue.vault.v1.VaultService/GetStatus";
pub const VAULT_SETUP: &str = "/fugue.vault.v1.VaultService/Setup";
pub const VAULT_UNLOCK: &str = "/fugue.vault.v1.VaultService/Unlock";
pub const VAULT_UNLOCK_WITH_RECOVERY: &str = "/fugue.vault.v1.VaultService/UnlockWithRecovery";
pub const VAULT_LOCK: &str = "/fugue.vault.v1.VaultService/Lock";
pub const LIST_SECRETS: &str = "/fugue.secrets.v1.SecretService/ListSecrets";
pub const PUT_SECRET: &str = "/fugue.secrets.v1.SecretService/PutSecret";
pub const LIST_PENDING: &str = "/fugue.interaction.v1.InteractionService/ListPending";
pub const ANSWER: &str = "/fugue.interaction.v1.InteractionService/Answer";
pub const DELETE_SECRET: &str = "/fugue.secrets.v1.SecretService/DeleteSecret";
pub const GET_PREFERENCES: &str = "/fugue.appstate.v1.AppStateService/GetPreferences";
pub const PUT_PREFERENCES: &str = "/fugue.appstate.v1.AppStateService/PutPreferences";
pub const LIST_WINDOWS: &str = "/fugue.appstate.v1.AppStateService/ListWindows";
pub const PUT_WINDOW: &str = "/fugue.appstate.v1.AppStateService/PutWindow";
pub const GET_WORKSPACE: &str = "/fugue.workspace.v1.WorkspaceService/GetWorkspace";
pub const GET_EFFECTIVE_CONFIG: &str = "/fugue.workspace.v1.WorkspaceService/GetEffectiveConfig";
pub const VALIDATE_CONFIG: &str = "/fugue.workspace.v1.WorkspaceService/ValidateConfig";
pub const UPDATE_WORKSPACE_CONFIG: &str = "/fugue.workspace.v1.WorkspaceService/UpdateWorkspaceConfig";
pub const CONFIRM_WORKSPACE_CONFIG: &str = "/fugue.workspace.v1.WorkspaceService/ConfirmWorkspaceConfig";
pub const REJECT_WORKSPACE_CONFIG: &str = "/fugue.workspace.v1.WorkspaceService/RejectWorkspaceConfig";
pub const LIST_WORKSPACE_DIR: &str = "/fugue.workspace.v1.WorkspaceService/ListWorkspaceDir";
pub const FIND_WORKSPACE_FILES: &str = "/fugue.workspace.v1.WorkspaceService/FindWorkspaceFiles";
pub const READ_LOCAL_FILE: &str = "/fugue.workspace.v1.WorkspaceService/ReadLocalFile";
pub const READ_WORKSPACE_FILE: &str = "/fugue.workspace.v1.WorkspaceService/ReadWorkspaceFile";
pub const WRITE_WORKSPACE_FILE: &str = "/fugue.workspace.v1.WorkspaceService/WriteWorkspaceFile";
pub const SET_OPEN_FILES: &str = "/fugue.workspace.v1.WorkspaceService/SetOpenFiles";
pub const READ_TURN_BASELINE: &str = "/fugue.workspace.v1.WorkspaceService/ReadTurnBaseline";
pub const PAGE_CHANNEL: &str = "/fugue.tasks.v1.TaskService/PageChannel";
pub const POST_CHANNEL_MESSAGE: &str = "/fugue.tasks.v1.TaskService/PostChannelMessage";
pub const PRUNE_WORKTREES: &str = "/fugue.tasks.v1.TaskService/PruneWorktrees";
pub const LIST_TEAMS: &str = "/fugue.tasks.v1.TaskService/ListTeams";
pub const GET_TEAM: &str = "/fugue.tasks.v1.TaskService/GetTeam";
pub const GET_PROPOSAL_DRAFT: &str = "/fugue.tasks.v1.TaskService/GetProposalDraft";
pub const BUILD_PROPOSAL_ANSWER: &str = "/fugue.tasks.v1.TaskService/BuildProposalAnswer";
pub const RECOVER_TASK: &str = "/fugue.tasks.v1.TaskService/RecoverTask";
pub const FOLLOW_UP_TASK: &str = "/fugue.tasks.v1.TaskService/FollowUpTask";
pub const STOP_TASK: &str = "/fugue.tasks.v1.TaskService/StopTask";
pub const RESTART_TASK: &str = "/fugue.tasks.v1.TaskService/RestartTask";
pub const LIST_WORK_ITEMS: &str = "/fugue.workitems.v1.WorkItemService/ListWorkItems";
pub const GET_WORK_ITEM: &str = "/fugue.workitems.v1.WorkItemService/GetWorkItem";
pub const CREATE_LOCAL_WORK_ITEM: &str = "/fugue.workitems.v1.WorkItemService/CreateLocalWorkItem";
pub const LINK_WORK_ITEM: &str = "/fugue.workitems.v1.WorkItemService/LinkWorkItem";
pub const DISMISS_LINK: &str = "/fugue.workitems.v1.WorkItemService/DismissLink";
pub const SET_WORK_ITEM_ROOTS: &str = "/fugue.workitems.v1.WorkItemService/SetWorkItemRoots";
pub const UPDATE_STEPS: &str = "/fugue.workitems.v1.WorkItemService/UpdateSteps";
pub const UPDATE_NOTE: &str = "/fugue.workitems.v1.WorkItemService/UpdateNote";
pub const SET_LOCAL_STATUS: &str = "/fugue.workitems.v1.WorkItemService/SetLocalStatus";
pub const ARCHIVE_WORK_ITEM: &str = "/fugue.workitems.v1.WorkItemService/ArchiveWorkItem";
pub const RESTORE_WORK_ITEM: &str = "/fugue.workitems.v1.WorkItemService/RestoreWorkItem";
pub const REFRESH_WORK_ITEMS: &str = "/fugue.workitems.v1.WorkItemService/RefreshWorkItems";
pub const LIST_ENTRIES: &str = "/fugue.memory.v1.MemoryService/ListEntries";
pub const SEARCH_ENTRIES: &str = "/fugue.memory.v1.MemoryService/SearchEntries";
pub const GET_ENTRY: &str = "/fugue.memory.v1.MemoryService/GetEntry";
pub const GET_ENTRY_HISTORY: &str = "/fugue.memory.v1.MemoryService/GetEntryHistory";
pub const WRITE_ENTRY: &str = "/fugue.memory.v1.MemoryService/WriteEntry";
pub const VERIFY_ENTRY: &str = "/fugue.memory.v1.MemoryService/VerifyEntry";
pub const RESTORE_ENTRY: &str = "/fugue.memory.v1.MemoryService/RestoreEntry";
pub const EXPORT_MEMORY: &str = "/fugue.memory.v1.MemoryService/ExportMemory";
pub const PREVIEW_IMPORT: &str = "/fugue.memory.v1.MemoryService/PreviewImport";
pub const APPLY_IMPORT: &str = "/fugue.memory.v1.MemoryService/ApplyImport";
pub const MUTE_UI_SESSION: &str = "/fugue.uiactions.v1.UiActionsService/MuteUISession";
pub const LIST_LANGUAGE_SERVERS: &str = "/fugue.lang.v1.LangService/ListLanguageServers";
pub const SET_LANGUAGE_CONSENT: &str = "/fugue.lang.v1.LangService/SetLanguageConsent";
pub const SYNC_DOCUMENT: &str = "/fugue.lang.v1.LangService/SyncDocument";
pub const GO_TO_DEFINITION: &str = "/fugue.lang.v1.LangService/GoToDefinition";

/// A method the app may call: its exact path, how it is called and the request size it may carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: &'static str,
    pub kind: CallKind,
    pub max_request_bytes: usize,
}

const fn row(path: &'static str, kind: CallKind, max_request_bytes: usize) -> Row {
    Row { path, kind, max_request_bytes }
}

/// The handshake. The Electron hostlink sends `Hello` itself and never lets a renderer call it, so it
/// has no row in the Electron table; here it is the client's own first call and has no row either.
pub(crate) const HANDSHAKE: Row = row(HELLO, CallKind::Unary, 1024);

/// The table is a slice, so a module ticket adds its rows without touching a count. No cap is above the Electron one (several are below it: see the vault rows). A write RPC has a row of its own, listed under the module that sends it.
pub const ROWS: &[Row] = &[
    row(HOST_STATUS, CallKind::Unary, 16),
    row(SUBSCRIBE, CallKind::ServerStream, 1024),
    // The session tree (FUG-406). The request holds two lists of up to 256 ids, a 256 byte query and a few scalars.
    row(LIST_SESSION_TREE, CallKind::Unary, 64 * 1024),
    row(LIST_WORKSPACES, CallKind::Unary, 256 * 1024),
    // The composer (FUG-413). Send, Steer and QueuePrompt carry the prompt text, at most `MAX_PROMPT_BYTES` (256 KiB, checked
    // before the request is built) plus ids and framing: 257 KiB. The host's own cap is 26 MiB because of attachments, which this
    // client does not send yet. Every other request is a few ids, a model or effort name and a draft choice.
    row(START_SESSION, CallKind::Unary, 2048),
    row(SEND, CallKind::Unary, 257 * 1024),
    row(STEER, CallKind::Unary, 257 * 1024),
    row(QUEUE_PROMPT, CallKind::Unary, 257 * 1024),
    row(CANCEL_QUEUED_PROMPTS, CallKind::Unary, 512),
    row(INTERRUPT, CallKind::Unary, 512),
    row(SET_SESSION_MODE, CallKind::Unary, 1024),
    row(SET_SESSION_MODEL, CallKind::Unary, 1024),
    row(CANCEL_SESSION_QUEUED, CallKind::Unary, 512),
    row(GET_DRAFT_COMPOSER, CallKind::Unary, 2048),
    row(GET_COMPOSER_STATE, CallKind::Unary, 512),
    // The transcript (FUG-409). A rows request holds a session id and three sequences; an item request two ids.
    row(TRANSCRIPT_ROWS, CallKind::Unary, 512),
    row(TRANSCRIPT_ITEM, CallKind::Unary, 1024),
    // Accounts (FUG-390). SubmitLoginCode carries a code of up to 1 KiB plus its ids and framing.
    row(LIST_ACCOUNTS, CallKind::Unary, 16),
    row(CHECK_ACCOUNTS, CallKind::Unary, 64),
    row(START_LOGIN, CallKind::Unary, 32),
    row(CANCEL_LOGIN, CallKind::Unary, 32),
    row(SUBMIT_LOGIN_CODE, CallKind::Unary, 2048),
    // Vault and secret store (FUG-400). A passphrase or a recovery key may be as large as the host reads for the
    // vault service (Electron's 64 KiB); the small requests carry no secret and have small caps.
    row(VAULT_GET_STATUS, CallKind::Unary, 16),
    row(VAULT_SETUP, CallKind::Unary, 64 * 1024),
    row(VAULT_UNLOCK, CallKind::Unary, 64 * 1024),
    row(VAULT_UNLOCK_WITH_RECOVERY, CallKind::Unary, 64 * 1024),
    row(VAULT_LOCK, CallKind::Unary, 16),
    row(LIST_SECRETS, CallKind::Unary, 256),
    // A secret value is at most 64 KiB; the rest is the scope, name (the host allows 64 bytes), description (<= 256 bytes) and ids.
    row(PUT_SECRET, CallKind::Unary, 72 * 1024),
    row(DELETE_SECRET, CallKind::Unary, 256),
    // Approvals (FUG-416, FUG-418). ListPending's request is empty (its answer may be ~29 MiB, which the transport takes: it reads
    // up to `MAX_MESSAGE_BYTES`). Answer carries a question's text (16 KiB each) and one secret value (64 KiB): the cap is the
    // host's own `InteractionRequestMaxBytes` (128 KiB, `internal/app/interaction.go`).
    row(LIST_PENDING, CallKind::Unary, 16),
    row(ANSWER, CallKind::Unary, 128 * 1024),
    // Desktop preferences (FUG-427). The document is at most 64 KiB (`MAX_PREFERENCES_BYTES`, checked before the request is built)
    // plus a command id and framing. Only the preferences calls and the two window calls of AppStateService are listed (see below).
    row(GET_PREFERENCES, CallKind::Unary, 16),
    row(PUT_PREFERENCES, CallKind::Unary, 65 * 1024),
    // The window's slot layout (FUG-436). ListWindows' request is empty; its answer (every saved window, at most 16 documents of up to
    // 64 KiB) is read by the transport. PutWindow carries one layout document of at most `MAX_LAYOUT_WRITE_BYTES` (2 KiB, checked
    // before the request is built) plus a window id, a command id, a revision and framing: 2 KiB + 256. DeleteWindow has no row.
    row(LIST_WINDOWS, CallKind::Unary, 16),
    row(PUT_WINDOW, CallKind::Unary, 2048 + 256),
    // Workspace configuration (FUG-427). A text is at most 256 KiB, the host's own cap for these methods
    // (`WorkspaceConfigMaxBytes`); a save is held to `MAX_SAVE_BYTES`, which leaves room for the ids. No root, file or delete call is listed.
    row(GET_WORKSPACE, CallKind::Unary, 512),
    row(GET_EFFECTIVE_CONFIG, CallKind::Unary, 512),
    row(VALIDATE_CONFIG, CallKind::Unary, 256 * 1024),
    row(UPDATE_WORKSPACE_CONFIG, CallKind::Unary, 256 * 1024),
    row(CONFIRM_WORKSPACE_CONFIG, CallKind::Unary, 1024),
    row(REJECT_WORKSPACE_CONFIG, CallKind::Unary, 1024),
    // The file rail, Quick open, file references and the lite editor (FUG-447). A request that carries ids and one path (at most 4096
    // bytes) or a query (256 bytes) has 8 KiB, tighter than Electron's 256 KiB for the same calls; ReadWorkspaceFile keeps 256 KiB.
    // WriteWorkspaceFile and SetOpenFiles carry one saved buffer (1 MiB) and use Electron's cap for it. CreateWorkspaceFile and ReadLocalImage are not listed.
    row(LIST_WORKSPACE_DIR, CallKind::Unary, 8 * 1024),
    row(FIND_WORKSPACE_FILES, CallKind::Unary, 8 * 1024),
    row(READ_LOCAL_FILE, CallKind::Unary, 8 * 1024),
    row(READ_TURN_BASELINE, CallKind::Unary, 8 * 1024),
    row(READ_WORKSPACE_FILE, CallKind::Unary, 256 * 1024),
    row(WRITE_WORKSPACE_FILE, CallKind::Unary, 1024 * 1024 + 64 * 1024),
    row(SET_OPEN_FILES, CallKind::Unary, 1024 * 1024 + 64 * 1024),
    // Tasks (FUG-447): the host reads at most 16 KiB for TaskService (`TasksRequestMaxBytes`); every method of the service is listed.
    row(PAGE_CHANNEL, CallKind::Unary, 16 * 1024),
    row(POST_CHANNEL_MESSAGE, CallKind::Unary, 16 * 1024),
    row(PRUNE_WORKTREES, CallKind::Unary, 16 * 1024),
    row(LIST_TEAMS, CallKind::Unary, 16 * 1024),
    row(GET_TEAM, CallKind::Unary, 16 * 1024),
    row(GET_PROPOSAL_DRAFT, CallKind::Unary, 16 * 1024),
    row(BUILD_PROPOSAL_ANSWER, CallKind::Unary, 16 * 1024),
    row(RECOVER_TASK, CallKind::Unary, 16 * 1024),
    row(FOLLOW_UP_TASK, CallKind::Unary, 16 * 1024),
    row(STOP_TASK, CallKind::Unary, 16 * 1024),
    row(RESTART_TASK, CallKind::Unary, 16 * 1024),
    // Work items and memory (FUG-447): the host reads at most 256 KiB (`MemoryRequestMaxBytes`); PreviewImport carries a whole export file (32 MiB) plus framing.
    row(LIST_WORK_ITEMS, CallKind::Unary, 256 * 1024),
    row(GET_WORK_ITEM, CallKind::Unary, 256 * 1024),
    row(CREATE_LOCAL_WORK_ITEM, CallKind::Unary, 256 * 1024),
    row(LINK_WORK_ITEM, CallKind::Unary, 256 * 1024),
    row(DISMISS_LINK, CallKind::Unary, 256 * 1024),
    row(SET_WORK_ITEM_ROOTS, CallKind::Unary, 256 * 1024),
    row(UPDATE_STEPS, CallKind::Unary, 256 * 1024),
    row(UPDATE_NOTE, CallKind::Unary, 256 * 1024),
    row(SET_LOCAL_STATUS, CallKind::Unary, 256 * 1024),
    row(ARCHIVE_WORK_ITEM, CallKind::Unary, 256 * 1024),
    row(RESTORE_WORK_ITEM, CallKind::Unary, 256 * 1024),
    row(REFRESH_WORK_ITEMS, CallKind::Unary, 256 * 1024),
    row(LIST_ENTRIES, CallKind::Unary, 256 * 1024),
    row(SEARCH_ENTRIES, CallKind::Unary, 256 * 1024),
    row(GET_ENTRY, CallKind::Unary, 256 * 1024),
    row(GET_ENTRY_HISTORY, CallKind::Unary, 256 * 1024),
    row(WRITE_ENTRY, CallKind::Unary, 256 * 1024),
    row(VERIFY_ENTRY, CallKind::Unary, 256 * 1024),
    row(RESTORE_ENTRY, CallKind::Unary, 256 * 1024),
    row(EXPORT_MEMORY, CallKind::Unary, 256 * 1024),
    row(APPLY_IMPORT, CallKind::Unary, 256 * 1024),
    row(PREVIEW_IMPORT, CallKind::Unary, 32 * 1024 * 1024 + 64 * 1024),
    // UI actions and language servers (FUG-447). MuteUISession carries two short strings. SyncDocument carries one unsaved buffer (1 MiB) plus
    // framing; the other language calls carry ids, a consent value or a path and a position, so they are small.
    row(MUTE_UI_SESSION, CallKind::Unary, 4 * 1024),
    row(LIST_LANGUAGE_SERVERS, CallKind::Unary, 4 * 1024),
    row(SET_LANGUAGE_CONSENT, CallKind::Unary, 4 * 1024),
    row(GO_TO_DEFINITION, CallKind::Unary, 8 * 1024),
    row(SYNC_DOCUMENT, CallKind::Unary, 1024 * 1024 + 64 * 1024),
];

/// Passes only an exact path with the call kind it is listed under and a request within its cap. Runs
/// before any request is built.
pub fn check(path: &str, kind: CallKind, request_bytes: usize) -> Result<(), LinkError> {
    let found = ROWS.iter().chain([&HANDSHAKE]).find(|r| r.path == path && r.kind == kind);
    match found {
        None => Err(LinkError::NotAllowed(path.to_owned())),
        Some(r) if request_bytes > r.max_request_bytes => Err(LinkError::RequestTooLarge(path.to_owned())),
        Some(_) => Ok(()),
    }
}

#[cfg(test)]
#[path = "allowlist_tests.rs"]
mod tests;

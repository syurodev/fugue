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

use super::composer_files::MAX_REFERENCE_TOTAL_BYTES;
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
pub const LIST_SESSION_PULLS: &str = "/fugue.pulls.v1.SessionPullService/ListSessionPulls";
pub const START_SESSION: &str = "/fugue.vendors.v1.VendorService/StartSession";
pub const SEND: &str = "/fugue.vendors.v1.VendorService/Send";
pub const STEER: &str = "/fugue.vendors.v1.VendorService/Steer";
pub const INTERRUPT: &str = "/fugue.vendors.v1.VendorService/Interrupt";
pub const RESUME_SESSION: &str = "/fugue.vendors.v1.VendorService/ResumeSession";
pub const CLOSE_SESSION: &str = "/fugue.vendors.v1.VendorService/CloseSession";
pub const SET_SESSION_MODE: &str = "/fugue.vendors.v1.VendorService/SetSessionMode";
pub const SET_SESSION_MODEL: &str = "/fugue.vendors.v1.VendorService/SetSessionModel";
pub const SET_SESSION_EFFORT: &str = "/fugue.vendors.v1.VendorService/SetSessionEffort";
pub const CANCEL_SESSION_QUEUED: &str = "/fugue.vendors.v1.VendorService/CancelSessionQueued";
pub const SEND_WAITING_NOW: &str = "/fugue.vendors.v1.VendorService/SendWaitingNow";
pub const QUEUE_PROMPT: &str = "/fugue.vendors.v1.VendorService/QueuePrompt";
pub const CANCEL_QUEUED_PROMPTS: &str = "/fugue.vendors.v1.VendorService/CancelQueuedPrompts";
pub const BACKGROUND_SESSION_TASK: &str = "/fugue.vendors.v1.VendorService/BackgroundSessionTask";
pub const STOP_SESSION_TASK: &str = "/fugue.vendors.v1.VendorService/StopSessionTask";
pub const GET_CONTEXT_USAGE: &str = "/fugue.vendors.v1.VendorService/GetContextUsage";
pub const GET_SESSION_MCP_STATUS: &str = "/fugue.vendors.v1.VendorService/GetSessionMcpStatus";
pub const RECONNECT_SESSION_MCP: &str = "/fugue.vendors.v1.VendorService/ReconnectSessionMcp";
pub const TOGGLE_SESSION_MCP: &str = "/fugue.vendors.v1.VendorService/ToggleSessionMcp";
pub const AUTHENTICATE_SESSION_MCP: &str = "/fugue.vendors.v1.VendorService/AuthenticateSessionMcp";
pub const SUBMIT_SESSION_MCP_OAUTH_CALLBACK: &str = "/fugue.vendors.v1.VendorService/SubmitSessionMcpOAuthCallback";
pub const GET_DRAFT_COMPOSER: &str = "/fugue.vendors.v1.ComposerService/GetDraftComposer";
pub const GET_COMPOSER_STATE: &str = "/fugue.vendors.v1.ComposerService/GetComposerState";
pub const GET_COMMAND_MENU: &str = "/fugue.vendors.v1.ComposerService/GetCommandMenu";
pub const CHECK_ATTACHMENTS: &str = "/fugue.vendors.v1.ComposerService/CheckAttachments";
pub const LIST_WORKSPACES: &str = "/fugue.workspace.v1.WorkspaceService/ListWorkspaces";
pub const TRANSCRIPT_ROWS: &str = "/fugue.transcript.v1.TranscriptService/TranscriptRows";
pub const TRANSCRIPT_ITEM: &str = "/fugue.transcript.v1.TranscriptService/TranscriptItem";
pub const TRANSCRIPT_ITEM_DETAIL: &str = "/fugue.transcript.v1.TranscriptService/TranscriptItemDetail";
pub const TRANSCRIPT_SUBAGENTS: &str = "/fugue.transcript.v1.TranscriptService/TranscriptSubagents";
pub const TRANSCRIPT_SUBAGENT_ROWS: &str = "/fugue.transcript.v1.TranscriptService/TranscriptSubagentRows";
pub const READ_REMOTE_IMAGE: &str = "/fugue.transcript.v1.TranscriptService/ReadRemoteImage";
pub const READ_MESSAGE_ATTACHMENT: &str = "/fugue.transcript.v1.TranscriptService/ReadMessageAttachment";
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
pub const READ_LOCAL_IMAGE: &str = "/fugue.workspace.v1.WorkspaceService/ReadLocalImage";
pub const READ_WORKSPACE_FILE: &str = "/fugue.workspace.v1.WorkspaceService/ReadWorkspaceFile";
pub const WRITE_WORKSPACE_FILE: &str = "/fugue.workspace.v1.WorkspaceService/WriteWorkspaceFile";
pub const SET_OPEN_FILES: &str = "/fugue.workspace.v1.WorkspaceService/SetOpenFiles";
pub const READ_TURN_BASELINE: &str = "/fugue.workspace.v1.WorkspaceService/ReadTurnBaseline";
pub const PAGE_CHANNEL: &str = "/fugue.tasks.v1.TaskService/PageChannel";
pub const LIST_TEAMS: &str = "/fugue.tasks.v1.TaskService/ListTeams";
pub const GET_TEAM: &str = "/fugue.tasks.v1.TaskService/GetTeam";
pub const GET_PROPOSAL_DRAFT: &str = "/fugue.tasks.v1.TaskService/GetProposalDraft";
pub const LIST_WORK_ITEMS: &str = "/fugue.workitems.v1.WorkItemService/ListWorkItems";
pub const GET_WORK_ITEM: &str = "/fugue.workitems.v1.WorkItemService/GetWorkItem";
pub const LIST_ENTRIES: &str = "/fugue.memory.v1.MemoryService/ListEntries";
pub const SEARCH_ENTRIES: &str = "/fugue.memory.v1.MemoryService/SearchEntries";
pub const GET_ENTRY: &str = "/fugue.memory.v1.MemoryService/GetEntry";
pub const GET_ENTRY_HISTORY: &str = "/fugue.memory.v1.MemoryService/GetEntryHistory";
pub const EXPORT_MEMORY: &str = "/fugue.memory.v1.MemoryService/ExportMemory";
pub const PREVIEW_IMPORT: &str = "/fugue.memory.v1.MemoryService/PreviewImport";
pub const MUTE_UI_SESSION: &str = "/fugue.uiactions.v1.UiActionsService/MuteUISession";
pub const WATCH_UI: &str = "/fugue.uiactions.v1.UiActionsService/Watch";
pub const GET_UI_REQUEST: &str = "/fugue.uiactions.v1.UiActionsService/GetRequest";
pub const LIST_LANGUAGE_SERVERS: &str = "/fugue.lang.v1.LangService/ListLanguageServers";
pub const SET_LANGUAGE_CONSENT: &str = "/fugue.lang.v1.LangService/SetLanguageConsent";
pub const SYNC_DOCUMENT: &str = "/fugue.lang.v1.LangService/SyncDocument";
pub const GO_TO_DEFINITION: &str = "/fugue.lang.v1.LangService/GoToDefinition";
pub const LIST_CONNECTIONS: &str = "/fugue.database.v1.DatabaseService/ListConnections";
pub const GET_CONNECTION: &str = "/fugue.database.v1.DatabaseService/GetConnection";
pub const SAVE_CONNECTION: &str = "/fugue.database.v1.DatabaseService/SaveConnection";
pub const DELETE_CONNECTION: &str = "/fugue.database.v1.DatabaseService/DeleteConnection";
pub const DUPLICATE_CONNECTION: &str = "/fugue.database.v1.DatabaseService/DuplicateConnection";
pub const PARSE_CONNECTION_URL: &str = "/fugue.database.v1.DatabaseService/ParseConnectionURL";
pub const TEST_CONNECTION: &str = "/fugue.database.v1.DatabaseService/TestConnection";
pub const PROVIDE_PASSWORD: &str = "/fugue.database.v1.DatabaseService/ProvidePassword";
pub const LIST_DATABASES: &str = "/fugue.database.v1.DatabaseService/ListDatabases";
pub const LIST_SCHEMAS: &str = "/fugue.database.v1.DatabaseService/ListSchemas";
pub const LIST_OBJECTS: &str = "/fugue.database.v1.DatabaseService/ListObjects";
pub const DESCRIBE_TABLE: &str = "/fugue.database.v1.DatabaseService/DescribeTable";
pub const REFRESH_SCHEMA: &str = "/fugue.database.v1.DatabaseService/RefreshSchema";
pub const OPEN_SESSION: &str = "/fugue.database.v1.DatabaseService/OpenSession";
pub const DB_CLOSE_SESSION: &str = "/fugue.database.v1.DatabaseService/CloseSession";
pub const BROWSE_TABLE: &str = "/fugue.database.v1.DatabaseService/BrowseTable";
pub const FETCH_PAGE: &str = "/fugue.database.v1.DatabaseService/FetchPage";
pub const COUNT_ROWS: &str = "/fugue.database.v1.DatabaseService/CountRows";
pub const CANCEL_QUERY: &str = "/fugue.database.v1.DatabaseService/CancelQuery";
pub const LIST_SSH_CONFIGS: &str = "/fugue.ssh.v1.SshConfigService/List";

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

/// Send, Steer and QueuePrompt: 25 MiB of attachments, 256 KiB of text and 8 KiB of framing, then the references with
/// their own framing. Under the host's 26 MiB cap.
const WRITE_MAX: usize = 25 * 1024 * 1024 + 264 * 1024 + MAX_REFERENCE_TOTAL_BYTES + 4 * 1024;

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
    // The pull requests of one session (FUG-685): a session id and a flag.
    row(LIST_SESSION_PULLS, CallKind::Unary, 1024),
    // The composer (FUG-413, FUG-580). Send, Steer and QueuePrompt carry the prompt text, at most `MAX_PROMPT_BYTES` (256 KiB,
    // checked before the request is built), the attachments and the references (`WRITE_MAX`). Every other request is a few
    // ids, a model or effort name and a draft choice.
    row(START_SESSION, CallKind::Unary, 2048),
    row(SEND, CallKind::Unary, WRITE_MAX),
    row(STEER, CallKind::Unary, WRITE_MAX),
    row(QUEUE_PROMPT, CallKind::Unary, WRITE_MAX),
    // Names, media types and sizes only, never a byte of a file: at most 32 files of two 512 byte fields each.
    row(CHECK_ATTACHMENTS, CallKind::Unary, 34 * 1024),
    row(CANCEL_QUEUED_PROMPTS, CallKind::Unary, 512),
    row(INTERRUPT, CallKind::Unary, 512),
    row(BACKGROUND_SESSION_TASK, CallKind::Unary, 1024),
    row(STOP_SESSION_TASK, CallKind::Unary, 1024),
    // The stopped-session banner (FUG-558). Both requests hold a command id and a session id only: the client sends
    // nothing else, so the host binds the session to the root it was created in.
    row(RESUME_SESSION, CallKind::Unary, 512),
    row(CLOSE_SESSION, CallKind::Unary, 512),
    row(SET_SESSION_MODE, CallKind::Unary, 1024),
    row(SET_SESSION_MODEL, CallKind::Unary, 1024),
    row(SET_SESSION_EFFORT, CallKind::Unary, 1024),
    row(CANCEL_SESSION_QUEUED, CallKind::Unary, 512),
    // "Send now" on a waiting message (FUG-684): a command id, a session id and an item id.
    row(SEND_WAITING_NOW, CallKind::Unary, 1024),
    // Context usage and MCP (FUG-581): a session id, or a command id, a session id and a server name of at most 128 bytes.
    // The callback request adds an address of at most 1024 bytes.
    row(GET_CONTEXT_USAGE, CallKind::Unary, 512),
    row(GET_SESSION_MCP_STATUS, CallKind::Unary, 512),
    row(RECONNECT_SESSION_MCP, CallKind::Unary, 1024),
    row(TOGGLE_SESSION_MCP, CallKind::Unary, 1024),
    row(AUTHENTICATE_SESSION_MCP, CallKind::Unary, 1024),
    row(SUBMIT_SESSION_MCP_OAUTH_CALLBACK, CallKind::Unary, 2048),
    row(GET_DRAFT_COMPOSER, CallKind::Unary, 2048),
    row(GET_COMPOSER_STATE, CallKind::Unary, 512),
    // The slash menu (FUG-579): ids, a folder name and a query of at most 256 bytes.
    row(GET_COMMAND_MENU, CallKind::Unary, 2048),
    // The transcript (FUG-409, FUG-553). A rows request holds a session id and three sequences; an item/detail request two ids.
    row(TRANSCRIPT_ROWS, CallKind::Unary, 512),
    row(TRANSCRIPT_ITEM, CallKind::Unary, 1024),
    row(TRANSCRIPT_ITEM_DETAIL, CallKind::Unary, 4 * 1024),
    // Subagents (FUG-555). TranscriptSubagents carries a session id and optional fallback count; TranscriptSubagentRows carries two ids and paging scalars.
    row(TRANSCRIPT_SUBAGENTS, CallKind::Unary, 512),
    row(TRANSCRIPT_SUBAGENT_ROWS, CallKind::Unary, 1024),
    row(READ_REMOTE_IMAGE, CallKind::Unary, 8 * 1024),
    // FUG-683: two ids and an index.
    row(READ_MESSAGE_ATTACHMENT, CallKind::Unary, 1024),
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
    // Desktop preferences (FUG-427). The document is at most 16 KiB (`MAX_PREFERENCES_BYTES`, checked before the request is built)
    // plus a command id and framing. Only the preferences calls and the two window calls of AppStateService are listed (see below).
    row(GET_PREFERENCES, CallKind::Unary, 16),
    row(PUT_PREFERENCES, CallKind::Unary, 17 * 1024),
    // The window's slot layout (FUG-436). ListWindows' request is empty; its answer (every saved window, at most 16 documents of up to
    // 64 KiB) is read by the transport. PutWindow carries one layout document of at most `MAX_LAYOUT_WRITE_BYTES` (16 KiB, checked
    // before the request is built) plus a window id, a command id, a revision and framing: 16 KiB + 256. DeleteWindow has no row.
    row(LIST_WINDOWS, CallKind::Unary, 16),
    row(PUT_WINDOW, CallKind::Unary, 16 * 1024 + 256),
    // Workspace configuration (FUG-427). A text is at most 256 KiB, the host's own cap for these methods
    // (`WorkspaceConfigMaxBytes`); a save is held to `MAX_SAVE_BYTES`, which leaves room for the ids. No root, file or delete call is listed.
    row(GET_WORKSPACE, CallKind::Unary, 512),
    row(GET_EFFECTIVE_CONFIG, CallKind::Unary, 512),
    row(VALIDATE_CONFIG, CallKind::Unary, 256 * 1024),
    row(UPDATE_WORKSPACE_CONFIG, CallKind::Unary, 256 * 1024),
    row(CONFIRM_WORKSPACE_CONFIG, CallKind::Unary, 1024),
    row(REJECT_WORKSPACE_CONFIG, CallKind::Unary, 1024),
    // The file rail, Quick open, file references and the lite editor (FUG-447). A request that carries ids and one path (at most 4096
    // bytes) or a query (256 bytes) has 8 KiB, tighter than Electron's 256 KiB for the same calls. WriteWorkspaceFile carries one saved
    // buffer (1 MiB) and uses Electron's cap for it; SetOpenFiles carries at most 256 OpenFile entries of ids and paths and no content
    // (the cap stays Electron's). CreateWorkspaceFile is not listed.
    row(LIST_WORKSPACE_DIR, CallKind::Unary, 8 * 1024),
    row(FIND_WORKSPACE_FILES, CallKind::Unary, 8 * 1024),
    row(READ_LOCAL_FILE, CallKind::Unary, 8 * 1024),
    row(READ_LOCAL_IMAGE, CallKind::Unary, 8 * 1024),
    row(READ_WORKSPACE_FILE, CallKind::Unary, 8 * 1024),
    row(READ_TURN_BASELINE, CallKind::Unary, 8 * 1024),
    row(WRITE_WORKSPACE_FILE, CallKind::Unary, 1024 * 1024 + 64 * 1024),
    row(SET_OPEN_FILES, CallKind::Unary, 1024 * 1024 + 64 * 1024),
    // Phase 3 reads (FUG-447), listed ahead of their modules: only the read methods of TaskService, WorkItemService and MemoryService.
    // The mutating ones come with the module ticket that calls them. A request that carries ids, a cursor or a filter has 8 KiB;
    // GetProposalDraft carries the owner's edits of a proposal and SearchEntries a query (16 KiB each); PreviewImport carries a whole
    // export file (32 MiB) plus framing, so it keeps the host's cap.
    row(PAGE_CHANNEL, CallKind::Unary, 8 * 1024),
    row(LIST_TEAMS, CallKind::Unary, 8 * 1024),
    row(GET_TEAM, CallKind::Unary, 8 * 1024),
    row(GET_PROPOSAL_DRAFT, CallKind::Unary, 16 * 1024),
    row(LIST_WORK_ITEMS, CallKind::Unary, 8 * 1024),
    row(GET_WORK_ITEM, CallKind::Unary, 8 * 1024),
    row(LIST_ENTRIES, CallKind::Unary, 8 * 1024),
    row(SEARCH_ENTRIES, CallKind::Unary, 16 * 1024),
    row(GET_ENTRY, CallKind::Unary, 8 * 1024),
    row(GET_ENTRY_HISTORY, CallKind::Unary, 8 * 1024),
    row(EXPORT_MEMORY, CallKind::Unary, 8 * 1024),
    row(PREVIEW_IMPORT, CallKind::Unary, 32 * 1024 * 1024 + 64 * 1024),
    // UI actions and language servers (FUG-447). MuteUISession carries two short strings. SyncDocument carries one unsaved buffer (1 MiB)
    // plus framing; the other language calls carry ids, a consent value or a path and a position, so they are small.
    row(MUTE_UI_SESSION, CallKind::Unary, 4 * 1024),
    // Watch carries a workspace id and the ids of the screens the app draws; GetRequest one id (FUG-514).
    row(WATCH_UI, CallKind::ServerStream, 8 * 1024),
    row(GET_UI_REQUEST, CallKind::Unary, 1024),
    row(LIST_LANGUAGE_SERVERS, CallKind::Unary, 4 * 1024),
    row(SET_LANGUAGE_CONSENT, CallKind::Unary, 4 * 1024),
    row(GO_TO_DEFINITION, CallKind::Unary, 8 * 1024),
    row(SYNC_DOCUMENT, CallKind::Unary, 1024 * 1024 + 64 * 1024),
    // Database connections, their test and their tree (FUG-528). A connection at the host's limits is mostly its two
    // lists (256 sensitive columns and 64 schema filters of 512 bytes), with three 4 KiB paths and two 4 KiB secrets: under
    // 192 KiB, which Save and Test get. A URL is at most 8 KiB, and ProvidePassword holds the two secrets. The rest
    // carry ids (a workspace id is at most 128 bytes). The three catalog rows also carry names the server gave: a
    // database of up to 256 bytes and a schema of up to 1 KiB, so each of them gets 2 KiB.
    row(LIST_CONNECTIONS, CallKind::Unary, 256),
    row(GET_CONNECTION, CallKind::Unary, 512),
    row(SAVE_CONNECTION, CallKind::Unary, 192 * 1024),
    row(DELETE_CONNECTION, CallKind::Unary, 512),
    row(DUPLICATE_CONNECTION, CallKind::Unary, 512),
    row(PARSE_CONNECTION_URL, CallKind::Unary, 8 * 1024 + 64),
    row(TEST_CONNECTION, CallKind::ServerStream, 192 * 1024),
    row(PROVIDE_PASSWORD, CallKind::Unary, 9 * 1024),
    row(LIST_DATABASES, CallKind::Unary, 512),
    row(LIST_SCHEMAS, CallKind::Unary, 2048),
    row(LIST_OBJECTS, CallKind::Unary, 2048),
    row(REFRESH_SCHEMA, CallKind::Unary, 2048),
    // The table workbench (FUG-531). DescribeTable carries ids, database, schema and table names (4 KiB); OpenSession
    // adds an optional database (1 KiB); BrowseTable and CountRows carry a WHERE filter of up to 64 KiB plus ids,
    // identifiers and (for BrowseTable) FK jump values.
    row(DESCRIBE_TABLE, CallKind::Unary, 4 * 1024),
    row(OPEN_SESSION, CallKind::Unary, 1024),
    row(DB_CLOSE_SESSION, CallKind::Unary, 512),
    row(BROWSE_TABLE, CallKind::Unary, 96 * 1024),
    row(FETCH_PAGE, CallKind::Unary, 1024),
    row(COUNT_ROWS, CallKind::Unary, 72 * 1024),
    row(CANCEL_QUERY, CallKind::Unary, 512),
    // The SSH configurations a connection may tunnel through (FUG-530), read only: a workspace id.
    row(LIST_SSH_CONFIGS, CallKind::Unary, 256),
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

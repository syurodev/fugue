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

/// No cap is above the Electron one (several are below it: see the vault rows). A write RPC has a row of its own, listed under the module that sends it.
pub const ROWS: [Row; 42] = [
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
mod tests {
    use super::*;

    #[test]
    fn each_path_passes_only_under_its_own_kind() {
        assert!(check(HELLO, CallKind::Unary, 0).is_ok());
        assert!(check(SUBSCRIBE, CallKind::ServerStream, 0).is_ok());
        assert!(matches!(check(SUBSCRIBE, CallKind::Unary, 0), Err(LinkError::NotAllowed(_))));
        assert!(matches!(check(HELLO, CallKind::ServerStream, 0), Err(LinkError::NotAllowed(_))));
    }

    #[test]
    fn an_unlisted_or_inexact_path_is_refused() {
        for path in ["/fugue.host.v1.HostService/Shutdown", "/fugue.host.v1.HostService/Hello/", "fugue.host.v1.HostService/Hello", ""] {
            assert!(matches!(check(path, CallKind::Unary, 0), Err(LinkError::NotAllowed(_))), "{path}");
        }
    }

    #[test]
    fn a_request_over_its_methods_cap_is_refused_and_one_at_the_cap_passes() {
        for row in ROWS.iter().chain([&HANDSHAKE]) {
            assert!(check(row.path, row.kind, row.max_request_bytes).is_ok(), "{}", row.path);
            assert!(matches!(check(row.path, row.kind, row.max_request_bytes + 1), Err(LinkError::RequestTooLarge(_))), "{}", row.path);
        }
    }

    #[test]
    fn the_caps_are_per_method() {
        assert!(check(HOST_STATUS, CallKind::Unary, 17).is_err());
        assert!(check(LIST_SESSION_TREE, CallKind::Unary, 17).is_ok());
    }

    #[test]
    fn the_accounts_caps_are_pinned() {
        let cap = |path| ROWS.iter().find(|r| r.path == path).map(|r| r.max_request_bytes);
        assert_eq!(cap(LIST_ACCOUNTS), Some(16));
        assert_eq!(cap(CHECK_ACCOUNTS), Some(64));
        assert_eq!(cap(START_LOGIN), Some(32));
        assert_eq!(cap(CANCEL_LOGIN), Some(32));
        assert_eq!(cap(SUBMIT_LOGIN_CODE), Some(2048));
    }

    #[test]
    fn the_transcript_caps_are_pinned() {
        let cap = |path| ROWS.iter().find(|r| r.path == path).map(|r| r.max_request_bytes);
        assert_eq!(cap(TRANSCRIPT_ROWS), Some(512));
        assert_eq!(cap(TRANSCRIPT_ITEM), Some(1024));
        // A 256 byte session id and three 10 digit sequences fit; the flat page read is gone.
        assert!(check(TRANSCRIPT_ROWS, CallKind::Unary, 256 + 3 * 12 + 16).is_ok());
        assert!(check(TRANSCRIPT_ROWS, CallKind::Unary, 513).is_err());
        assert!(check("/fugue.transcript.v1.TranscriptService/TranscriptPage", CallKind::Unary, 0).is_err());
    }

    #[test]
    fn the_composer_caps_are_pinned_and_a_max_prompt_fits_its_row() {
        let cap = |path| ROWS.iter().find(|r| r.path == path).map(|r| r.max_request_bytes);
        assert_eq!(cap(SEND), Some(257 * 1024));
        assert_eq!(cap(STEER), Some(257 * 1024));
        assert_eq!(cap(START_SESSION), Some(2048));
        assert_eq!(cap(INTERRUPT), Some(512));
        assert_eq!(cap(CANCEL_SESSION_QUEUED), Some(512));
        assert_eq!(cap(SET_SESSION_MODE), Some(1024));
        assert_eq!(cap(SET_SESSION_MODEL), Some(1024));
        assert_eq!(cap(GET_DRAFT_COMPOSER), Some(2048));
        assert_eq!(cap(GET_COMPOSER_STATE), Some(512));
        // A 256 KiB prompt, a 36 byte command id, a 256 byte session id and framing fit; a megabyte does not.
        assert!(check(SEND, CallKind::Unary, 256 * 1024 + 36 + 256 + 64).is_ok());
        assert!(check(STEER, CallKind::Unary, 1024 * 1024).is_err());
        assert!(check(INTERRUPT, CallKind::Unary, 4096).is_err());
        // The host's own limit (25 MiB of attachments) is far above: this client never gets near it.
        assert!(cap(SEND).is_some_and(|c| c < 25 * 1024 * 1024));
    }

    #[test]
    fn the_session_tree_cap_is_pinned() {
        let cap = |path| ROWS.iter().find(|r| r.path == path).map(|r| r.max_request_bytes);
        assert_eq!(cap(LIST_SESSION_TREE), Some(64 * 1024));
        // Two lists of 256 ids of 64 bytes plus a 256 byte query fit well under 64 KiB.
        assert!(check(LIST_SESSION_TREE, CallKind::Unary, 2 * 256 * 70 + 256 + 64).is_ok());
        assert!(check(LIST_SESSION_TREE, CallKind::Unary, 64 * 1024 + 1).is_err());
    }

    #[test]
    fn the_vault_caps_are_pinned_and_stay_under_electrons() {
        let cap = |path| ROWS.iter().find(|r| r.path == path).map(|r| r.max_request_bytes);
        assert_eq!(cap(VAULT_GET_STATUS), Some(16));
        assert_eq!(cap(VAULT_SETUP), Some(64 * 1024));
        assert_eq!(cap(VAULT_UNLOCK), Some(64 * 1024));
        assert_eq!(cap(VAULT_UNLOCK_WITH_RECOVERY), Some(64 * 1024));
        assert_eq!(cap(VAULT_LOCK), Some(16));
        assert_eq!(cap(LIST_SECRETS), Some(256));
        assert_eq!(cap(PUT_SECRET), Some(72 * 1024));
        assert_eq!(cap(DELETE_SECRET), Some(256));
        // Electron: VAULT_REQUEST_MAX_BYTES = 64 KiB, SECRET_REQUEST_MAX_BYTES = 128 KiB.
        for path in [VAULT_GET_STATUS, VAULT_SETUP, VAULT_UNLOCK, VAULT_UNLOCK_WITH_RECOVERY, VAULT_LOCK] {
            assert!(cap(path).is_some_and(|c| c <= 64 * 1024), "{path}");
        }
        for path in [LIST_SECRETS, PUT_SECRET, DELETE_SECRET] {
            assert!(cap(path).is_some_and(|c| c <= 128 * 1024), "{path}");
        }
    }

    #[test]
    fn a_max_size_secret_fits_its_row_and_one_byte_over_the_row_does_not() {
        // 64 KiB value + 256 name + 256 description + scope id, command id and framing.
        assert!(check(PUT_SECRET, CallKind::Unary, 64 * 1024 + 256 + 256 + 200).is_ok());
        assert!(check(PUT_SECRET, CallKind::Unary, 72 * 1024 + 1).is_err());
        assert!(check(VAULT_UNLOCK, CallKind::Unary, 64 * 1024 + 1).is_err());
    }

    #[test]
    fn the_approvals_caps_are_pinned() {
        let cap = |path| ROWS.iter().find(|r| r.path == path).map(|r| r.max_request_bytes);
        assert_eq!(cap(LIST_PENDING), Some(16));
        // The host's `InteractionRequestMaxBytes`: a 64 KiB secret value beside four 16 KiB answers.
        assert_eq!(cap(ANSWER), Some(128 * 1024));
        assert!(check(ANSWER, CallKind::Unary, 64 * 1024 + 4 * 16 * 1024).is_ok());
        assert!(check(ANSWER, CallKind::Unary, 128 * 1024 + 1).is_err());
        assert!(check(ANSWER, CallKind::Unary, 4096).is_ok());
        assert!(check(LIST_PENDING, CallKind::Unary, 17).is_err());
    }

    #[test]
    fn the_settings_caps_are_pinned_and_only_their_methods_are_listed() {
        let cap = |path| ROWS.iter().find(|r| r.path == path).map(|r| r.max_request_bytes);
        assert_eq!(cap(GET_PREFERENCES), Some(16));
        assert_eq!(cap(PUT_PREFERENCES), Some(65 * 1024));
        assert_eq!(cap(UPDATE_WORKSPACE_CONFIG), Some(256 * 1024));
        assert_eq!(cap(VALIDATE_CONFIG), Some(256 * 1024));
        assert_eq!(cap(CONFIRM_WORKSPACE_CONFIG), Some(1024));
        assert_eq!(cap(REJECT_WORKSPACE_CONFIG), Some(1024));
        // A 64 KiB document and a command id fit; the same call over the row does not.
        assert!(check(PUT_PREFERENCES, CallKind::Unary, 64 * 1024 + 36 + 64).is_ok());
        assert!(check(PUT_PREFERENCES, CallKind::Unary, 65 * 1024 + 1).is_err());
        for path in [
            "/fugue.appstate.v1.AppStateService/DeleteWindow",
            "/fugue.workspace.v1.WorkspaceService/AddRoot",
            "/fugue.workspace.v1.WorkspaceService/RemoveRoot",
            "/fugue.workspace.v1.WorkspaceService/UpdateRoot",
            "/fugue.workspace.v1.WorkspaceService/DeleteWorkspace",
            "/fugue.workspace.v1.WorkspaceService/CreateWorkspace",
            "/fugue.workspace.v1.WorkspaceService/PatchWorkspaceConfig",
            "/fugue.workspace.v1.WorkspaceService/WriteWorkspaceFile",
        ] {
            assert!(matches!(check(path, CallKind::Unary, 0), Err(LinkError::NotAllowed(_))), "{path}");
        }
    }

    #[test]
    fn the_window_layout_caps_are_pinned_and_delete_stays_refused() {
        let cap = |path| ROWS.iter().find(|r| r.path == path).map(|r| r.max_request_bytes);
        assert_eq!(cap(LIST_WINDOWS), Some(16));
        assert_eq!(cap(PUT_WINDOW), Some(2304));
        // A largest layout (2 KiB), two 36 byte ids, a revision and framing fit; the same call over the row does not.
        assert!(check(PUT_WINDOW, CallKind::Unary, 2048 + 36 + 36 + 16 + 64).is_ok());
        assert!(check(PUT_WINDOW, CallKind::Unary, 2304 + 1).is_err());
        assert!(check(LIST_WINDOWS, CallKind::Unary, 17).is_err());
        // Far under the host's own 96 KiB request cap for the service.
        assert!(cap(PUT_WINDOW).is_some_and(|c| c < 96 * 1024));
        assert!(matches!(check("/fugue.appstate.v1.AppStateService/DeleteWindow", CallKind::Unary, 0), Err(LinkError::NotAllowed(_))));
        assert!(matches!(check("/fugue.appstate.v1.AppStateService/GetWindow", CallKind::Unary, 0), Err(LinkError::NotAllowed(_))));
    }

    #[test]
    fn no_path_is_listed_twice() {
        let mut paths: Vec<_> = ROWS.iter().map(|r| r.path).collect();
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), ROWS.len());
    }
}

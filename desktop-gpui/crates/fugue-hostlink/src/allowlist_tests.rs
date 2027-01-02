//! The allowlist: kinds, caps and the refusal of everything unlisted.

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
    assert_eq!(cap(READ_MESSAGE_ATTACHMENT), Some(1024));
    // A 256 byte session id and three 10 digit sequences fit; the flat page read is gone.
    assert!(check(TRANSCRIPT_ROWS, CallKind::Unary, 256 + 3 * 12 + 16).is_ok());
    assert!(check(TRANSCRIPT_ROWS, CallKind::Unary, 513).is_err());
    assert!(check("/fugue.transcript.v1.TranscriptService/TranscriptPage", CallKind::Unary, 0).is_err());
}

#[test]
fn the_composer_caps_are_pinned_and_a_max_prompt_fits_its_row() {
    let cap = |path| ROWS.iter().find(|r| r.path == path).map(|r| r.max_request_bytes);
    // The three writes that carry attachments: 25 MiB of files, 256 KiB of text, 64 KiB of references and framing,
    // under the host's 26 MiB.
    for path in [SEND, STEER, QUEUE_PROMPT] {
        assert_eq!(cap(path), Some((25 * 1024 + 256 + 8 + 64 + 4) * 1024), "{path}");
        assert!(cap(path).is_some_and(|c| c < 26 * 1024 * 1024), "{path}");
    }
    // The check carries names and sizes, never bytes.
    assert_eq!(cap(CHECK_ATTACHMENTS), Some(34 * 1024));
    assert_eq!(cap(START_SESSION), Some(2048));
    assert_eq!(cap(INTERRUPT), Some(512));
    assert_eq!(cap(CANCEL_SESSION_QUEUED), Some(512));
    assert_eq!(cap(SEND_WAITING_NOW), Some(1024));
    assert_eq!(cap(RESUME_SESSION), Some(512));
    assert_eq!(cap(CLOSE_SESSION), Some(512));
    assert!(check(RESUME_SESSION, CallKind::Unary, 4096).is_err());
    assert!(check(CLOSE_SESSION, CallKind::Unary, 4096).is_err());
    assert_eq!(cap(SET_SESSION_MODE), Some(1024));
    assert_eq!(cap(SET_SESSION_MODEL), Some(1024));
    assert_eq!(cap(SET_SESSION_EFFORT), Some(1024));
    assert_eq!(cap(GET_DRAFT_COMPOSER), Some(2048));
    assert_eq!(cap(GET_COMPOSER_STATE), Some(512));
    assert_eq!(cap(GET_COMMAND_MENU), Some(2048));
    assert!(check(GET_COMMAND_MENU, CallKind::Unary, 4096).is_err());
    // A 256 KiB prompt, a 36 byte command id, a 256 byte session id and framing fit; a megabyte does not.
    assert!(check(SEND, CallKind::Unary, 256 * 1024 + 36 + 256 + 64).is_ok());
    assert!(check(STEER, CallKind::Unary, 26 * 1024 * 1024).is_err());
    assert!(check(CHECK_ATTACHMENTS, CallKind::Unary, 64 * 1024).is_err());
    assert!(check(INTERRUPT, CallKind::Unary, 4096).is_err());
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
    assert_eq!(cap(PUT_PREFERENCES), Some(17 * 1024));
    assert_eq!(cap(UPDATE_WORKSPACE_CONFIG), Some(256 * 1024));
    assert_eq!(cap(VALIDATE_CONFIG), Some(256 * 1024));
    assert_eq!(cap(CONFIRM_WORKSPACE_CONFIG), Some(1024));
    assert_eq!(cap(REJECT_WORKSPACE_CONFIG), Some(1024));
    // A 16 KiB document and a command id fit; the same call over the row does not.
    assert!(check(PUT_PREFERENCES, CallKind::Unary, 16 * 1024 + 36 + 64).is_ok());
    assert!(check(PUT_PREFERENCES, CallKind::Unary, 17 * 1024 + 1).is_err());
    for path in [
        "/fugue.appstate.v1.AppStateService/DeleteWindow",
        "/fugue.workspace.v1.WorkspaceService/AddRoot",
        "/fugue.workspace.v1.WorkspaceService/RemoveRoot",
        "/fugue.workspace.v1.WorkspaceService/UpdateRoot",
        "/fugue.workspace.v1.WorkspaceService/DeleteWorkspace",
        "/fugue.workspace.v1.WorkspaceService/CreateWorkspace",
        "/fugue.workspace.v1.WorkspaceService/PatchWorkspaceConfig",
        "/fugue.workspace.v1.WorkspaceService/CreateWorkspaceFile",
    ] {
        assert!(matches!(check(path, CallKind::Unary, 0), Err(LinkError::NotAllowed(_))), "{path}");
    }
}

#[test]
fn the_window_layout_caps_are_pinned_and_delete_stays_refused() {
    let cap = |path| ROWS.iter().find(|r| r.path == path).map(|r| r.max_request_bytes);
    assert_eq!(cap(LIST_WINDOWS), Some(16));
    assert_eq!(cap(PUT_WINDOW), Some(16 * 1024 + 256));
    assert_eq!(crate::MAX_LAYOUT_WRITE_BYTES, 16 * 1024);
    // A largest layout (16 KiB), two 36 byte ids, a revision and framing fit; the same call over the row does not.
    assert!(check(PUT_WINDOW, CallKind::Unary, 16 * 1024 + 36 + 36 + 16 + 64).is_ok());
    assert!(check(PUT_WINDOW, CallKind::Unary, 16 * 1024 + 257).is_err());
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

#[test]
fn the_phase_3_workspace_file_caps_are_pinned() {
    let cap = |path| ROWS.iter().find(|r| r.path == path).map(|r| r.max_request_bytes);
    // The requests that carry ids and a path (a path is at most 4096 bytes) or a 256 byte query have a small cap of their own.
    for path in [
        LIST_WORKSPACE_DIR,
        FIND_WORKSPACE_FILES,
        READ_LOCAL_FILE,
        READ_LOCAL_IMAGE,
        READ_REMOTE_IMAGE,
        READ_WORKSPACE_FILE,
        READ_TURN_BASELINE,
    ] {
        assert_eq!(cap(path), Some(8 * 1024), "{path}");
    }
    // Electron: WORKSPACE_FILE_REQUEST_MAX_BYTES, one saved buffer of 1 MiB plus framing.
    assert_eq!(cap(WRITE_WORKSPACE_FILE), Some(1024 * 1024 + 64 * 1024));
    assert_eq!(cap(SET_OPEN_FILES), Some(1024 * 1024 + 64 * 1024));
    assert!(check(WRITE_WORKSPACE_FILE, CallKind::Unary, 1024 * 1024 + 4096).is_ok());
    assert!(check(WRITE_WORKSPACE_FILE, CallKind::Unary, 1024 * 1024 + 64 * 1024 + 1).is_err());
    assert!(check(READ_LOCAL_FILE, CallKind::Unary, 8 * 1024 + 1).is_err());
    assert!(check(READ_LOCAL_IMAGE, CallKind::Unary, 8 * 1024 + 1).is_err());
    assert!(check(READ_REMOTE_IMAGE, CallKind::Unary, 8 * 1024 + 1).is_err());
    assert!(check(READ_WORKSPACE_FILE, CallKind::Unary, 8 * 1024 + 1).is_err());
    // Not listed: the file-creating call.
    assert!(matches!(check("/fugue.workspace.v1.WorkspaceService/CreateWorkspaceFile", CallKind::Unary, 0), Err(LinkError::NotAllowed(_))));
}

#[test]
fn the_phase_3_service_caps_are_pinned() {
    let cap = |path| ROWS.iter().find(|r| r.path == path).map(|r| r.max_request_bytes);
    for path in
        [PAGE_CHANNEL, LIST_TEAMS, GET_TEAM, LIST_WORK_ITEMS, GET_WORK_ITEM, LIST_ENTRIES, GET_ENTRY, GET_ENTRY_HISTORY, EXPORT_MEMORY]
    {
        assert_eq!(cap(path), Some(8 * 1024), "{path}");
    }
    // The owner's edits of a proposal ride in the request.
    assert_eq!(cap(GET_PROPOSAL_DRAFT), Some(16 * 1024));
    // A search query rides in the request.
    assert_eq!(cap(SEARCH_ENTRIES), Some(16 * 1024));
    // PreviewImport carries a whole export file (32 MiB) plus framing; no other memory call may.
    assert_eq!(cap(PREVIEW_IMPORT), Some(32 * 1024 * 1024 + 64 * 1024));
    assert!(check(PREVIEW_IMPORT, CallKind::Unary, 32 * 1024 * 1024).is_ok());
    assert!(check(GET_ENTRY, CallKind::Unary, 8 * 1024 + 1).is_err());
    assert!(check(GET_PROPOSAL_DRAFT, CallKind::Unary, 16 * 1024 + 1).is_err());
    assert_eq!(cap(MUTE_UI_SESSION), Some(4 * 1024));
    assert_eq!(cap(LIST_LANGUAGE_SERVERS), Some(4 * 1024));
    assert_eq!(cap(SET_LANGUAGE_CONSENT), Some(4 * 1024));
    assert_eq!(cap(GO_TO_DEFINITION), Some(8 * 1024));
    // SyncDocument carries one unsaved buffer (1 MiB) plus framing.
    assert_eq!(cap(SYNC_DOCUMENT), Some(1024 * 1024 + 64 * 1024));
    assert!(check(SYNC_DOCUMENT, CallKind::Unary, 1024 * 1024 + 64 * 1024 + 1).is_err());
}

#[test]
fn the_mutating_rows_of_phase_3_services_and_the_other_modules_are_absent() {
    // They come back with the module ticket that calls them.
    for path in [
        "/fugue.tasks.v1.TaskService/PruneWorktrees",
        "/fugue.tasks.v1.TaskService/PostChannelMessage",
        "/fugue.tasks.v1.TaskService/BuildProposalAnswer",
        "/fugue.tasks.v1.TaskService/RecoverTask",
        "/fugue.tasks.v1.TaskService/FollowUpTask",
        "/fugue.tasks.v1.TaskService/StopTask",
        "/fugue.tasks.v1.TaskService/RestartTask",
        "/fugue.workitems.v1.WorkItemService/CreateLocalWorkItem",
        "/fugue.workitems.v1.WorkItemService/LinkWorkItem",
        "/fugue.workitems.v1.WorkItemService/DismissLink",
        "/fugue.workitems.v1.WorkItemService/SetWorkItemRoots",
        "/fugue.workitems.v1.WorkItemService/UpdateSteps",
        "/fugue.workitems.v1.WorkItemService/UpdateNote",
        "/fugue.workitems.v1.WorkItemService/SetLocalStatus",
        "/fugue.workitems.v1.WorkItemService/ArchiveWorkItem",
        "/fugue.workitems.v1.WorkItemService/RestoreWorkItem",
        "/fugue.workitems.v1.WorkItemService/RefreshWorkItems",
        "/fugue.memory.v1.MemoryService/WriteEntry",
        "/fugue.memory.v1.MemoryService/VerifyEntry",
        "/fugue.memory.v1.MemoryService/RestoreEntry",
        "/fugue.memory.v1.MemoryService/ApplyImport",
        // One method each of the modules whose protos are compiled but whose rows come with their own tickets.
        "/fugue.apiclient.v1.ApiClientService/ListCollections",
        "/fugue.argocd.v1.ArgoCdService/ListProfiles",
    ] {
        assert!(matches!(check(path, CallKind::Unary, 0), Err(LinkError::NotAllowed(_))), "{path}");
    }
}

#[test]
fn the_database_caps_are_pinned_and_its_other_methods_are_refused() {
    let cap = |path| ROWS.iter().find(|r| r.path == path).map(|r| r.max_request_bytes);
    assert_eq!(cap(LIST_CONNECTIONS), Some(256));
    for path in [GET_CONNECTION, DELETE_CONNECTION, DUPLICATE_CONNECTION, LIST_DATABASES] {
        assert_eq!(cap(path), Some(512), "{path}");
    }
    for path in [LIST_SCHEMAS, LIST_OBJECTS, REFRESH_SCHEMA] {
        assert_eq!(cap(path), Some(2048), "{path}");
    }
    assert_eq!(cap(SAVE_CONNECTION), Some(192 * 1024));
    assert_eq!(cap(TEST_CONNECTION), Some(192 * 1024));
    assert_eq!(cap(PARSE_CONNECTION_URL), Some(8 * 1024 + 64));
    assert_eq!(cap(PROVIDE_PASSWORD), Some(9 * 1024));
    // The test is a stream and nothing else.
    assert!(check(TEST_CONNECTION, CallKind::ServerStream, 1024).is_ok());
    assert!(matches!(check(TEST_CONNECTION, CallKind::Unary, 1024), Err(LinkError::NotAllowed(_))));
    // Of the SSH configurations only the list is read: nothing writes, tests or trusts one here.
    assert_eq!(cap(LIST_SSH_CONFIGS), Some(256));
    for method in ["Get", "Save", "Delete", "Test", "TrustHostKey", "ProvideSecret"] {
        let path = format!("/fugue.ssh.v1.SshConfigService/{method}");
        assert!(matches!(check(&path, CallKind::Unary, 0), Err(LinkError::NotAllowed(_))), "{path}");
    }
    // The table workbench rows (FUG-531).
    assert_eq!(cap(DESCRIBE_TABLE), Some(4 * 1024));
    assert_eq!(cap(OPEN_SESSION), Some(1024));
    assert_eq!(cap(DB_CLOSE_SESSION), Some(512));
    assert_eq!(cap(BROWSE_TABLE), Some(96 * 1024));
    assert_eq!(cap(FETCH_PAGE), Some(1024));
    assert_eq!(cap(COUNT_ROWS), Some(72 * 1024));
    assert_eq!(cap(CANCEL_QUERY), Some(512));
    // A 64 KiB WHERE filter fits BrowseTable and CountRows; anything over their caps is refused.
    assert!(check(BROWSE_TABLE, CallKind::Unary, 64 * 1024 + 4096).is_ok());
    assert!(check(BROWSE_TABLE, CallKind::Unary, 96 * 1024 + 1).is_err());
    assert!(check(COUNT_ROWS, CallKind::Unary, 64 * 1024 + 4096).is_ok());
    assert!(check(COUNT_ROWS, CallKind::Unary, 72 * 1024 + 1).is_err());
    // Queries, DDL, completions, cell viewer and exports stay refused here.
    for method in ["TableDdl", "CompletionSnapshot", "RunQuery", "FetchCell", "ExportResult"] {
        let path = format!("/fugue.database.v1.DatabaseService/{method}");
        assert!(matches!(check(&path, CallKind::Unary, 0), Err(LinkError::NotAllowed(_))), "{path}");
    }
}

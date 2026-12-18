// The Connect methods a renderer may reach. The hostlink enforces it on every
// open request; a renderer cannot widen it. Hello is sent by the hostlink
// itself with a fixed client kind, and Shutdown, AcquireHeavySlot and every
// method not listed here never leave the renderer (ES-05).
//
// Only the methods E0 and E1 screens use are listed. A screen that needs
// another method adds it here, with its own request limit, in the same change.
import type { DescMethod } from "@bufbuild/protobuf";
import { AccountService } from "../gen/fugue/accounts/v1/accounts_pb";
import { ApiClientService } from "../gen/fugue/apiclient/v1/apiclient_pb";
import { AppStateService } from "../gen/fugue/appstate/v1/appstate_pb";
import { DatabaseService } from "../gen/fugue/database/v1/database_pb";
import { HostService } from "../gen/fugue/host/v1/host_pb";
import { InteractionService } from "../gen/fugue/interaction/v1/interaction_pb";
import { LangService } from "../gen/fugue/lang/v1/lang_pb";
import { MemoryService } from "../gen/fugue/memory/v1/memory_pb";
import { SecretService } from "../gen/fugue/secrets/v1/secrets_pb";
import { SshConfigService } from "../gen/fugue/ssh/v1/ssh_pb";
import { TaskService } from "../gen/fugue/tasks/v1/tasks_pb";
import { TranscriptService } from "../gen/fugue/transcript/v1/transcript_pb";
import { UiActionsService } from "../gen/fugue/uiactions/v1/uiactions_pb";
import { VaultService } from "../gen/fugue/vault/v1/vault_pb";
import { VendorService } from "../gen/fugue/vendors/v1/vendors_pb";
import { WorkItemService } from "../gen/fugue/workitems/v1/workitems_pb";
import { WorkspaceService } from "../gen/fugue/workspace/v1/workspace_pb";
import type { CallKind } from "./protocol";

export interface Rule {
  readonly method: DescMethod;
  readonly kind: CallKind;
  /** Largest request body, in bytes (the message without envelope framing). */
  readonly maxRequestBytes: number;
}

/** The Connect path of a method: `/<package>.<Service>/<Method>`. */
export function procedureOf(method: DescMethod): string {
  return `/${method.parent.typeName}/${method.name}`;
}

function rule(method: DescMethod, kind: CallKind, maxRequestBytes: number): Rule {
  const expected = method.methodKind === "unary" ? "unary" : "stream";
  if (expected !== kind) throw new Error(`allowlist: ${procedureOf(method)} is ${method.methodKind}, not ${kind}`);
  return { method, kind, maxRequestBytes };
}

/**
 * app.InteractionRequestMaxBytes in the Go host: one 64 KiB secret value plus
 * four 16 KiB text answers. Keep the two equal.
 */
export const INTERACTION_REQUEST_MAX_BYTES = 64 * 1024 + 4 * 16 * 1024;

/** internal/hostapi/secrets_handler.go: secretsRequestMaxBytes. Keep in sync with the host read limit. */
export const SECRET_REQUEST_MAX_BYTES = 128 * 1024;

/** internal/app/vault_service.go: VaultRequestMaxBytes. Keep in sync with the host read limit. */
export const VAULT_REQUEST_MAX_BYTES = 64 * 1024;

/** internal/app/vendor_service.go: VendorRequestMaxBytes. Keep in sync with the host read limit. */
export const VENDOR_REQUEST_MAX_BYTES = 1 << 20;

/** app.VendorInputMaxBytes: the cap for Send, all attachments of a turn (25 MiB) plus 1 MiB for text and framing. */
export const VENDOR_INPUT_MAX_BYTES = 25 * (1 << 20) + (1 << 20);

/** app.WorkspaceConfigMaxBytes: the host's read cap for every WorkspaceService request. */
export const WORKSPACE_REQUEST_MAX_BYTES = 256 * 1024;

/**
 * app.WorkspaceRequestMaxBytes: the WorkspaceService read cap on the host, one saved buffer (1 MiB)
 * plus framing. The editor's WriteWorkspaceFile and SetOpenFiles use it; every other workspace
 * call stays at WORKSPACE_REQUEST_MAX_BYTES here, as the host's handlers hold them to.
 */
export const WORKSPACE_FILE_REQUEST_MAX_BYTES = (1 << 20) + 64 * 1024;

/** internal/app/tasks_service.go: TasksRequestMaxBytes. Keep in sync with the host read limit. */
export const TASKS_REQUEST_MAX_BYTES = 16 * 1024;

/**
 * internal/app/appstate_service.go: AppStateRequestMaxBytes. The largest legal
 * request carries a 64 KiB layout; the host refuses anything over it. Keep the
 * two equal.
 */
export const APPSTATE_REQUEST_MAX_BYTES = 96 * 1024;

/**
 * internal/app/login_service.go: LoginCodeMaxBytes (1 KiB). SubmitLoginCode
 * carries a code up to 1 KiB plus command_id, login_id, and protobuf framing.
 */
export const LOGIN_CODE_MAX_BYTES = 1024;
export const SUBMIT_LOGIN_CODE_REQUEST_MAX_BYTES = LOGIN_CODE_MAX_BYTES + 1024;

/** app.MemoryRequestMaxBytes: the host's read cap for every MemoryService request except PreviewImport. */
export const MEMORY_REQUEST_MAX_BYTES = 256 * 1024;

/** app.MemoryExportImportWireMaxBytes: PreviewImport carries a whole export file (32 MiB) plus framing. */
export const MEMORY_IMPORT_REQUEST_MAX_BYTES = 32 * 1024 * 1024 + 64 * 1024;

/** internal/hostapi/server.go: WorkItemService handler uses connect.WithReadMaxBytes(app.MemoryRequestMaxBytes). */
export const WORKITEM_REQUEST_MAX_BYTES = MEMORY_REQUEST_MAX_BYTES;

/**
 * app.LangRequestMaxBytes: the LangService read cap on the host, one synced buffer (1 MiB) plus framing.
 * Keep the two equal.
 */
export const LANG_REQUEST_MAX_BYTES = (1 << 20) + 64 * 1024;

/** internal/hostapi/apiclient_handler.go: apiClientRequestMaxBytes (the 1 MiB file limit plus framing headroom). Keep the two equal. */
export const API_CLIENT_REQUEST_MAX_BYTES = (1 << 20) + 64 * 1024;

/** internal/hostapi/ssh_handler.go: sshRequestMaxBytes. A configuration is small and a secret is at most 4 KiB. Keep the two equal. */
export const SSH_REQUEST_MAX_BYTES = 64 * 1024;

/** internal/hostapi/uiactions_handler.go: uiactionsRequestMaxBytes. Two short strings; keep the two equal. */
export const UIACTIONS_REQUEST_MAX_BYTES = 4 * 1024;

/**
 * internal/hostapi/database_handler.go: databaseRequestMaxBytes. The largest request is a connection with 256 column patterns of 512
 * bytes, a 4 KiB path or three and two 4 KiB secrets. Keep the two equal.
 */
export const DATABASE_REQUEST_MAX_BYTES = 256 * 1024;

/**
 * internal/hostapi/database_handler.go: databaseRequestMaxBytes, the read cap of the whole DatabaseService: 1 MiB of SQL plus
 * framing. The export (FUG-306) and the table workbench's requests (a filter is at most 64 KiB, a foreign key's values are cut cells)
 * take this cap. Keep the two equal.
 */
export const DATABASE_QUERY_REQUEST_MAX_BYTES = (1 << 20) + 64 * 1024;

/** The key file chooser IPC (FUG-287) answers with a path only; the main process refuses one longer than the host's key path limit (4096 bytes). */
export const KEY_FILE_PATH_MAX_BYTES = 4096;

export const ALLOWED_RULES: readonly Rule[] = [
  // HostStatusRequest has no fields.
  rule(HostService.method.hostStatus, "unary", 16),
  // A topic name and an optional cursor.
  rule(HostService.method.subscribe, "stream", 1024),
  // A session id, a sequence and a limit.
  rule(TranscriptService.method.transcriptPage, "unary", 512),
  // A session id and an item id.
  rule(TranscriptService.method.transcriptItem, "unary", 512),
  // ListPendingRequest has no fields.
  rule(InteractionService.method.listPending, "unary", 16),
  // A request id, an outcome and the answers: the host's own read cap for
  // InteractionService requests, so a legal answer is never refused here and
  // nothing the host would refuse goes out.
  rule(InteractionService.method.answer, "unary", INTERACTION_REQUEST_MAX_BYTES),
  // SecretService read limit in internal/hostapi/secrets_handler.go (secretsRequestMaxBytes).
  rule(SecretService.method.listSecrets, "unary", SECRET_REQUEST_MAX_BYTES),
  // Vault and secret store (FUG-146). Every cap is the host's own read cap for the service.
  rule(SecretService.method.putSecret, "unary", SECRET_REQUEST_MAX_BYTES),
  rule(SecretService.method.deleteSecret, "unary", SECRET_REQUEST_MAX_BYTES),
  // VaultService read limit in internal/app/vault_service.go (VaultRequestMaxBytes).
  rule(VaultService.method.getStatus, "unary", VAULT_REQUEST_MAX_BYTES),
  rule(VaultService.method.setup, "unary", VAULT_REQUEST_MAX_BYTES),
  rule(VaultService.method.unlock, "unary", VAULT_REQUEST_MAX_BYTES),
  rule(VaultService.method.unlockWithRecovery, "unary", VAULT_REQUEST_MAX_BYTES),
  rule(VaultService.method.lock, "unary", VAULT_REQUEST_MAX_BYTES),
  // VendorService read limit in internal/app/vendor_service.go (VendorRequestMaxBytes).
  rule(VendorService.method.listSessions, "unary", VENDOR_REQUEST_MAX_BYTES),
  // The grouped sidebar tree (FUG-392). The GPUI client reads it; the Electron renderer may in a later step.
  rule(VendorService.method.listSessionTree, "unary", VENDOR_REQUEST_MAX_BYTES),
  // Composer and session list (FUG-143). The caps are the host's own read caps.
  rule(VendorService.method.probeVendors, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.listVendorModels, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.startSession, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.send, "unary", VENDOR_INPUT_MAX_BYTES),
  rule(VendorService.method.steer, "unary", VENDOR_INPUT_MAX_BYTES),
  rule(VendorService.method.interrupt, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.setSessionMode, "unary", VENDOR_REQUEST_MAX_BYTES),
  // The composer's slash command menu (FUG-159).
  rule(VendorService.method.listCommands, "unary", VENDOR_REQUEST_MAX_BYTES),
  // Failure UX session recovery (FUG-149).
  rule(VendorService.method.resumeSession, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.closeSession, "unary", VENDOR_REQUEST_MAX_BYTES),
  // Live session parity controls (FUG-197).
  rule(VendorService.method.setSessionModel, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.getContextUsage, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.getSessionMcpStatus, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.reconnectSessionMcp, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.toggleSessionMcp, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.authenticateSessionMcp, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.submitSessionMcpOAuthCallback, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.stopSessionTask, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.backgroundSessionTask, "unary", VENDOR_REQUEST_MAX_BYTES),
  rule(VendorService.method.cancelSessionQueued, "unary", VENDOR_REQUEST_MAX_BYTES),
  // TaskService read & unknown-task recovery (FUG-149). Cap matches internal/app/tasks_service.go.
  rule(TaskService.method.listTeams, "unary", TASKS_REQUEST_MAX_BYTES),
  rule(TaskService.method.getTeam, "unary", TASKS_REQUEST_MAX_BYTES),
  rule(TaskService.method.recoverTask, "unary", TASKS_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.listWorkspaces, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.getWorkspace, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  // Workspace dialogs and settings (FUG-148). Every cap is the host's own read cap for the service.
  rule(WorkspaceService.method.createWorkspace, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.getEffectiveConfig, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.validateConfig, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.updateWorkspaceConfig, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.patchWorkspaceConfig, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.confirmWorkspaceConfig, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.rejectWorkspaceConfig, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.addRoot, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.removeRoot, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.updateRoot, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.deleteWorkspace, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  // Local images in the transcript (FUG-156) and @ mentions dir listing (FUG-246).
  rule(WorkspaceService.method.readLocalImage, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  // File references in the transcript (FUG-261): one read-only call, app-only on the host.
  rule(WorkspaceService.method.readLocalFile, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.listWorkspaceDir, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  // The lite editor (FUG-264): the extended read, the conditional save and the open-file set. All app-only on the host.
  rule(WorkspaceService.method.readWorkspaceFile, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.writeWorkspaceFile, "unary", WORKSPACE_FILE_REQUEST_MAX_BYTES),
  rule(WorkspaceService.method.setOpenFiles, "unary", WORKSPACE_FILE_REQUEST_MAX_BYTES),
  // New .sql file (FUG-293): creates a file in a writable root and never replaces one. It is in the host's large-request group with the save.
  rule(WorkspaceService.method.createWorkspaceFile, "unary", WORKSPACE_FILE_REQUEST_MAX_BYTES),
  // Files rail and Quick open (FUG-267): a workspace id, a query of at most 256 bytes and a limit. App-only on the host.
  rule(WorkspaceService.method.findWorkspaceFiles, "unary", WORKSPACE_REQUEST_MAX_BYTES),
  // App state (FUG-162): window layouts and preferences. The cap is the host's own read cap.
  rule(AppStateService.method.listWindows, "unary", APPSTATE_REQUEST_MAX_BYTES),
  rule(AppStateService.method.putWindow, "unary", APPSTATE_REQUEST_MAX_BYTES),
  rule(AppStateService.method.deleteWindow, "unary", APPSTATE_REQUEST_MAX_BYTES),
  rule(AppStateService.method.getPreferences, "unary", APPSTATE_REQUEST_MAX_BYTES),
  rule(AppStateService.method.putPreferences, "unary", APPSTATE_REQUEST_MAX_BYTES),
  // Accounts and quota (FUG-145): tight per-message caps matching proto fields and app.LoginCodeMaxBytes (1 KiB).
  // ListAccountsRequest has no fields.
  rule(AccountService.method.listAccounts, "unary", 16),
  // CheckAccountsRequest carries a small repeated Vendor enum list.
  rule(AccountService.method.checkAccounts, "unary", 64),
  // StartLoginRequest and CancelLoginRequest carry one Vendor enum.
  rule(AccountService.method.startLogin, "unary", 32),
  rule(AccountService.method.cancelLogin, "unary", 32),
  // SubmitLoginCodeRequest carries command_id, login_id and code (<= app.LoginCodeMaxBytes = 1 KiB).
  rule(AccountService.method.submitLoginCode, "unary", SUBMIT_LOGIN_CODE_REQUEST_MAX_BYTES),
  // Team proposal card and team board (FUG-147): the rest of TaskService, at the host's own read cap. ListTeams, GetTeam and RecoverTask are above.
  rule(TaskService.method.pageChannel, "unary", TASKS_REQUEST_MAX_BYTES),
  rule(TaskService.method.postChannelMessage, "unary", TASKS_REQUEST_MAX_BYTES),
  rule(TaskService.method.pruneWorktrees, "unary", TASKS_REQUEST_MAX_BYTES),
  // Follow up a done task (FUG-171): command_id, ids, a message of at most 4 KiB and the write scope, inside the same cap.
  rule(TaskService.method.followUpTask, "unary", TASKS_REQUEST_MAX_BYTES),
  // Stop and restart a team task from Agent Detail (FUG-28): command_id, ids, the expected team revision and a short reason, inside the same cap.
  rule(TaskService.method.stopTask, "unary", TASKS_REQUEST_MAX_BYTES),
  rule(TaskService.method.restartTask, "unary", TASKS_REQUEST_MAX_BYTES),
  // Workspace memory (FUG-210): every method, at the host's own read caps. Import and apply are app-only on the host.
  rule(MemoryService.method.listEntries, "unary", MEMORY_REQUEST_MAX_BYTES),
  rule(MemoryService.method.searchEntries, "unary", MEMORY_REQUEST_MAX_BYTES),
  rule(MemoryService.method.getEntry, "unary", MEMORY_REQUEST_MAX_BYTES),
  rule(MemoryService.method.getEntryHistory, "unary", MEMORY_REQUEST_MAX_BYTES),
  rule(MemoryService.method.writeEntry, "unary", MEMORY_REQUEST_MAX_BYTES),
  rule(MemoryService.method.verifyEntry, "unary", MEMORY_REQUEST_MAX_BYTES),
  rule(MemoryService.method.restoreEntry, "unary", MEMORY_REQUEST_MAX_BYTES),
  rule(MemoryService.method.exportMemory, "unary", MEMORY_REQUEST_MAX_BYTES),
  rule(MemoryService.method.previewImport, "unary", MEMORY_IMPORT_REQUEST_MAX_BYTES),
  rule(MemoryService.method.applyImport, "unary", MEMORY_REQUEST_MAX_BYTES),
  // Work items (FUG-212): every method used by workitemsActions.ts, matching the host's WorkItemService read cap.
  rule(WorkItemService.method.listWorkItems, "unary", WORKITEM_REQUEST_MAX_BYTES),
  rule(WorkItemService.method.getWorkItem, "unary", WORKITEM_REQUEST_MAX_BYTES),
  rule(WorkItemService.method.createLocalWorkItem, "unary", WORKITEM_REQUEST_MAX_BYTES),
  rule(WorkItemService.method.linkWorkItem, "unary", WORKITEM_REQUEST_MAX_BYTES),
  rule(WorkItemService.method.dismissLink, "unary", WORKITEM_REQUEST_MAX_BYTES),
  rule(WorkItemService.method.setWorkItemRoots, "unary", WORKITEM_REQUEST_MAX_BYTES),
  rule(WorkItemService.method.updateSteps, "unary", WORKITEM_REQUEST_MAX_BYTES),
  rule(WorkItemService.method.updateNote, "unary", WORKITEM_REQUEST_MAX_BYTES),
  rule(WorkItemService.method.setLocalStatus, "unary", WORKITEM_REQUEST_MAX_BYTES),
  rule(WorkItemService.method.archiveWorkItem, "unary", WORKITEM_REQUEST_MAX_BYTES),
  rule(WorkItemService.method.restoreWorkItem, "unary", WORKITEM_REQUEST_MAX_BYTES),
  rule(WorkItemService.method.refreshWorkItems, "unary", WORKITEM_REQUEST_MAX_BYTES),
  // Go to definition (FUG-268): language servers installed on the machine. App-only on the host. Without these rules
  // the hostlink refuses every call with a bare permission_denied and the File tab can only say "not available".
  rule(LangService.method.listLanguageServers, "unary", LANG_REQUEST_MAX_BYTES),
  rule(LangService.method.setLanguageConsent, "unary", LANG_REQUEST_MAX_BYTES),
  rule(LangService.method.syncDocument, "unary", LANG_REQUEST_MAX_BYTES),
  rule(LangService.method.goToDefinition, "unary", LANG_REQUEST_MAX_BYTES),
  // SSH configurations (FUG-287): every method of SshConfigService, app-only on the host. Test is the one server-streaming call.
  // Without these rules the hostlink refuses every call with a bare permission_denied.
  rule(SshConfigService.method.list, "unary", SSH_REQUEST_MAX_BYTES),
  rule(SshConfigService.method.get, "unary", SSH_REQUEST_MAX_BYTES),
  rule(SshConfigService.method.save, "unary", SSH_REQUEST_MAX_BYTES),
  rule(SshConfigService.method.delete, "unary", SSH_REQUEST_MAX_BYTES),
  rule(SshConfigService.method.duplicate, "unary", SSH_REQUEST_MAX_BYTES),
  rule(SshConfigService.method.importCandidates, "unary", SSH_REQUEST_MAX_BYTES),
  rule(SshConfigService.method.test, "stream", SSH_REQUEST_MAX_BYTES),
  rule(SshConfigService.method.trustHostKey, "unary", SSH_REQUEST_MAX_BYTES),
  rule(SshConfigService.method.provideSecret, "unary", SSH_REQUEST_MAX_BYTES),
  // API client collections and environments (FUG-351): the file and environment RPCs of ApiClientService, app-only on the host.
  rule(ApiClientService.method.listCollections, "unary", API_CLIENT_REQUEST_MAX_BYTES),
  rule(ApiClientService.method.getRequest, "unary", API_CLIENT_REQUEST_MAX_BYTES),
  rule(ApiClientService.method.saveRequest, "unary", API_CLIENT_REQUEST_MAX_BYTES),
  rule(ApiClientService.method.deleteRequest, "unary", API_CLIENT_REQUEST_MAX_BYTES),
  rule(ApiClientService.method.moveRequest, "unary", API_CLIENT_REQUEST_MAX_BYTES),
  rule(ApiClientService.method.listEnvironments, "unary", API_CLIENT_REQUEST_MAX_BYTES),
  rule(ApiClientService.method.saveEnvironment, "unary", API_CLIENT_REQUEST_MAX_BYTES),
  rule(ApiClientService.method.deleteEnvironment, "unary", API_CLIENT_REQUEST_MAX_BYTES),
  rule(ApiClientService.method.setActiveEnvironment, "unary", API_CLIENT_REQUEST_MAX_BYTES),
  rule(ApiClientService.method.getActiveEnvironment, "unary", API_CLIENT_REQUEST_MAX_BYTES),
  // Send and Cancel (FUG-352): Send is the server-streaming call, and the inline request of an unsaved edit rides in its body. The two
  // binding calls are the approval dialog of a secret's first use (AC-21). The history and save-grant RPCs stay shut until S1f.
  rule(ApiClientService.method.send, "stream", API_CLIENT_REQUEST_MAX_BYTES),
  rule(ApiClientService.method.cancel, "unary", API_CLIENT_REQUEST_MAX_BYTES),
  rule(ApiClientService.method.listSecretBindings, "unary", API_CLIENT_REQUEST_MAX_BYTES),
  rule(ApiClientService.method.approveSecretBinding, "unary", API_CLIENT_REQUEST_MAX_BYTES),
  // Agent drives the app (FUG-303): the one call is the mute after the user declines a draft. It opens, fills and saves nothing.
  rule(UiActionsService.method.muteUISession, "unary", UIACTIONS_REQUEST_MAX_BYTES),
  // Database connections and their catalog (FUG-291): the connection and catalog RPCs of DatabaseService, app-only on the host.
  // TestConnection is the one server-streaming call.
  rule(DatabaseService.method.listConnections, "unary", DATABASE_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.saveConnection, "unary", DATABASE_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.deleteConnection, "unary", DATABASE_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.duplicateConnection, "unary", DATABASE_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.parseConnectionURL, "unary", DATABASE_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.testConnection, "stream", DATABASE_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.listDatabases, "unary", DATABASE_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.providePassword, "unary", DATABASE_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.listSchemas, "unary", DATABASE_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.listObjects, "unary", DATABASE_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.refreshSchema, "unary", DATABASE_REQUEST_MAX_BYTES),
  // Export (FUG-306). A session is how an export reads, and ExportResult takes a grant token, never a path. RegisterExportGrant is
  // not listed on purpose: only the main process, through the hostlink's own call, may register the file a save dialog chose.
  rule(DatabaseService.method.openSession, "unary", DATABASE_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.closeSession, "unary", DATABASE_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.exportResult, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
  // The table workbench and its result grid (FUG-292): structure, a session per table tab, the browse of a table, its exact
  // count and the paging of a result.
  rule(DatabaseService.method.describeTable, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.tableDdl, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.browseTable, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.countRows, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.fetchPage, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.fetchCell, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.cancelQuery, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
  // Running SQL from a .sql file (FUG-293): RunQuery (1 MiB of SQL), the transaction, the history search and the completion snapshot. The host
  // gives the whole DatabaseService one read cap, so these take it. ClearHistory and RegisterExportGrant stay shut: no screen calls the
  // first, and only the main process may call the second.
  rule(DatabaseService.method.runQuery, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.transactionState, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.commit, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.rollback, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.listHistory, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
  rule(DatabaseService.method.completionSnapshot, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES),
];

const byPath: ReadonlyMap<string, Rule> = new Map(ALLOWED_RULES.map((r) => [procedureOf(r.method), r]));

/** Why a request is refused, or null when it may go to the host. */
export type Refusal = "not_allowlisted" | "kind_mismatch" | "request_too_large";

export function checkRequest(path: string, kind: CallKind, bodyBytes: number): Refusal | null {
  const found = byPath.get(path);
  if (!found) return "not_allowlisted";
  if (found.kind !== kind) return "kind_mismatch";
  if (bodyBytes > found.maxRequestBytes) return "request_too_large";
  return null;
}

/** The allowed method for a path; the renderer worker uses it to find the response schema. */
export function methodOf(path: string): DescMethod | undefined {
  return byPath.get(path)?.method;
}

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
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
import {
  ALLOWED_RULES,
  API_CLIENT_REQUEST_MAX_BYTES,
  APPSTATE_REQUEST_MAX_BYTES,
  checkRequest,
  DATABASE_QUERY_REQUEST_MAX_BYTES,
  DATABASE_REQUEST_MAX_BYTES,
  INTERACTION_REQUEST_MAX_BYTES,
  LANG_REQUEST_MAX_BYTES,
  LOGIN_CODE_MAX_BYTES,
  MEMORY_IMPORT_REQUEST_MAX_BYTES,
  MEMORY_REQUEST_MAX_BYTES,
  methodOf,
  procedureOf,
  SECRET_REQUEST_MAX_BYTES,
  SSH_REQUEST_MAX_BYTES,
  SUBMIT_LOGIN_CODE_REQUEST_MAX_BYTES,
  TASKS_REQUEST_MAX_BYTES,
  UIACTIONS_REQUEST_MAX_BYTES,
  VAULT_REQUEST_MAX_BYTES,
  VENDOR_INPUT_MAX_BYTES,
  VENDOR_REQUEST_MAX_BYTES,
  WORKITEM_REQUEST_MAX_BYTES,
  WORKSPACE_FILE_REQUEST_MAX_BYTES,
  WORKSPACE_REQUEST_MAX_BYTES,
} from "./allowlist";

const HOST = "/fugue.host.v1.HostService";

describe("allowlist", () => {
  it("allows listed methods with the right kind", () => {
    expect(checkRequest(`${HOST}/HostStatus`, "unary", 0)).toBeNull();
    expect(checkRequest(`${HOST}/Subscribe`, "stream", 100)).toBeNull();
  });

  it.each(["Hello", "Shutdown", "AcquireHeavySlot", "NoSuchMethod"])("refuses %s", (name) => {
    expect(checkRequest(`${HOST}/${name}`, "unary", 0)).toBe("not_allowlisted");
    expect(checkRequest(`${HOST}/${name}`, "stream", 0)).toBe("not_allowlisted");
  });

  it("refuses services that are not listed", () => {
    expect(checkRequest("/fugue.vault.v1.OtherService/Unlock", "unary", 0)).toBe("not_allowlisted");
    expect(checkRequest("/other.Service/Method", "unary", 0)).toBe("not_allowlisted");
    expect(checkRequest("", "unary", 0)).toBe("not_allowlisted");
    expect(checkRequest(`${HOST}/hoststatus`, "unary", 0)).toBe("not_allowlisted");
    expect(checkRequest(`${HOST}/HostStatus/`, "unary", 0)).toBe("not_allowlisted");
  });

  it("refuses the wrong call kind", () => {
    expect(checkRequest(`${HOST}/Subscribe`, "unary", 0)).toBe("kind_mismatch");
    expect(checkRequest(`${HOST}/HostStatus`, "stream", 0)).toBe("kind_mismatch");
  });

  it("refuses an oversized request", () => {
    for (const rule of ALLOWED_RULES) {
      expect(checkRequest(procedureOf(rule.method), rule.kind, rule.maxRequestBytes + 1)).toBe("request_too_large");
    }
  });

  it("lists exactly the E0/E1 methods, each with its own request limit", () => {
    expect(ALLOWED_RULES.map((r) => `${procedureOf(r.method)} ${r.kind} ${r.maxRequestBytes}`)).toEqual([
      `${HOST}/HostStatus unary 16`,
      `${HOST}/Subscribe stream 1024`,
      "/fugue.transcript.v1.TranscriptService/TranscriptPage unary 512",
      "/fugue.transcript.v1.TranscriptService/TranscriptItem unary 512",
      "/fugue.interaction.v1.InteractionService/ListPending unary 16",
      `/fugue.interaction.v1.InteractionService/Answer unary ${INTERACTION_REQUEST_MAX_BYTES}`,
      `/fugue.secrets.v1.SecretService/ListSecrets unary ${SECRET_REQUEST_MAX_BYTES}`,
      `/fugue.secrets.v1.SecretService/PutSecret unary ${SECRET_REQUEST_MAX_BYTES}`,
      `/fugue.secrets.v1.SecretService/DeleteSecret unary ${SECRET_REQUEST_MAX_BYTES}`,
      `/fugue.vault.v1.VaultService/GetStatus unary ${VAULT_REQUEST_MAX_BYTES}`,
      `/fugue.vault.v1.VaultService/Setup unary ${VAULT_REQUEST_MAX_BYTES}`,
      `/fugue.vault.v1.VaultService/Unlock unary ${VAULT_REQUEST_MAX_BYTES}`,
      `/fugue.vault.v1.VaultService/UnlockWithRecovery unary ${VAULT_REQUEST_MAX_BYTES}`,
      `/fugue.vault.v1.VaultService/Lock unary ${VAULT_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/ListSessions unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/ListSessionTree unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/ProbeVendors unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/ListVendorModels unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/StartSession unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/Send unary ${VENDOR_INPUT_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/Steer unary ${VENDOR_INPUT_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/Interrupt unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/SetSessionMode unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/ListCommands unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/ResumeSession unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/CloseSession unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/SetSessionModel unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/GetContextUsage unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/GetSessionMcpStatus unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/ReconnectSessionMcp unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/ToggleSessionMcp unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/AuthenticateSessionMcp unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/SubmitSessionMcpOAuthCallback unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/StopSessionTask unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/BackgroundSessionTask unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.vendors.v1.VendorService/CancelSessionQueued unary ${VENDOR_REQUEST_MAX_BYTES}`,
      `/fugue.tasks.v1.TaskService/ListTeams unary ${TASKS_REQUEST_MAX_BYTES}`,
      `/fugue.tasks.v1.TaskService/GetTeam unary ${TASKS_REQUEST_MAX_BYTES}`,
      `/fugue.tasks.v1.TaskService/RecoverTask unary ${TASKS_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/ListWorkspaces unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/GetWorkspace unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/CreateWorkspace unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/GetEffectiveConfig unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/ValidateConfig unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/UpdateWorkspaceConfig unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/PatchWorkspaceConfig unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/ConfirmWorkspaceConfig unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/RejectWorkspaceConfig unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/AddRoot unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/RemoveRoot unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/UpdateRoot unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/DeleteWorkspace unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/ReadLocalImage unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/ReadLocalFile unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/ListWorkspaceDir unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/ReadWorkspaceFile unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/WriteWorkspaceFile unary ${WORKSPACE_FILE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/SetOpenFiles unary ${WORKSPACE_FILE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/CreateWorkspaceFile unary ${WORKSPACE_FILE_REQUEST_MAX_BYTES}`,
      `/fugue.workspace.v1.WorkspaceService/FindWorkspaceFiles unary ${WORKSPACE_REQUEST_MAX_BYTES}`,
      `/fugue.appstate.v1.AppStateService/ListWindows unary ${APPSTATE_REQUEST_MAX_BYTES}`,
      `/fugue.appstate.v1.AppStateService/PutWindow unary ${APPSTATE_REQUEST_MAX_BYTES}`,
      `/fugue.appstate.v1.AppStateService/DeleteWindow unary ${APPSTATE_REQUEST_MAX_BYTES}`,
      `/fugue.appstate.v1.AppStateService/GetPreferences unary ${APPSTATE_REQUEST_MAX_BYTES}`,
      `/fugue.appstate.v1.AppStateService/PutPreferences unary ${APPSTATE_REQUEST_MAX_BYTES}`,
      "/fugue.accounts.v1.AccountService/ListAccounts unary 16",
      "/fugue.accounts.v1.AccountService/CheckAccounts unary 64",
      "/fugue.accounts.v1.AccountService/StartLogin unary 32",
      "/fugue.accounts.v1.AccountService/CancelLogin unary 32",
      `/fugue.accounts.v1.AccountService/SubmitLoginCode unary ${SUBMIT_LOGIN_CODE_REQUEST_MAX_BYTES}`,
      `/fugue.tasks.v1.TaskService/PageChannel unary ${TASKS_REQUEST_MAX_BYTES}`,
      `/fugue.tasks.v1.TaskService/PostChannelMessage unary ${TASKS_REQUEST_MAX_BYTES}`,
      `/fugue.tasks.v1.TaskService/PruneWorktrees unary ${TASKS_REQUEST_MAX_BYTES}`,
      `/fugue.tasks.v1.TaskService/FollowUpTask unary ${TASKS_REQUEST_MAX_BYTES}`,
      `/fugue.tasks.v1.TaskService/StopTask unary ${TASKS_REQUEST_MAX_BYTES}`,
      `/fugue.tasks.v1.TaskService/RestartTask unary ${TASKS_REQUEST_MAX_BYTES}`,
      `/fugue.memory.v1.MemoryService/ListEntries unary ${MEMORY_REQUEST_MAX_BYTES}`,
      `/fugue.memory.v1.MemoryService/SearchEntries unary ${MEMORY_REQUEST_MAX_BYTES}`,
      `/fugue.memory.v1.MemoryService/GetEntry unary ${MEMORY_REQUEST_MAX_BYTES}`,
      `/fugue.memory.v1.MemoryService/GetEntryHistory unary ${MEMORY_REQUEST_MAX_BYTES}`,
      `/fugue.memory.v1.MemoryService/WriteEntry unary ${MEMORY_REQUEST_MAX_BYTES}`,
      `/fugue.memory.v1.MemoryService/VerifyEntry unary ${MEMORY_REQUEST_MAX_BYTES}`,
      `/fugue.memory.v1.MemoryService/RestoreEntry unary ${MEMORY_REQUEST_MAX_BYTES}`,
      `/fugue.memory.v1.MemoryService/ExportMemory unary ${MEMORY_REQUEST_MAX_BYTES}`,
      `/fugue.memory.v1.MemoryService/PreviewImport unary ${MEMORY_IMPORT_REQUEST_MAX_BYTES}`,
      `/fugue.memory.v1.MemoryService/ApplyImport unary ${MEMORY_REQUEST_MAX_BYTES}`,
      `/fugue.workitems.v1.WorkItemService/ListWorkItems unary ${WORKITEM_REQUEST_MAX_BYTES}`,
      `/fugue.workitems.v1.WorkItemService/GetWorkItem unary ${WORKITEM_REQUEST_MAX_BYTES}`,
      `/fugue.workitems.v1.WorkItemService/CreateLocalWorkItem unary ${WORKITEM_REQUEST_MAX_BYTES}`,
      `/fugue.workitems.v1.WorkItemService/LinkWorkItem unary ${WORKITEM_REQUEST_MAX_BYTES}`,
      `/fugue.workitems.v1.WorkItemService/DismissLink unary ${WORKITEM_REQUEST_MAX_BYTES}`,
      `/fugue.workitems.v1.WorkItemService/SetWorkItemRoots unary ${WORKITEM_REQUEST_MAX_BYTES}`,
      `/fugue.workitems.v1.WorkItemService/UpdateSteps unary ${WORKITEM_REQUEST_MAX_BYTES}`,
      `/fugue.workitems.v1.WorkItemService/UpdateNote unary ${WORKITEM_REQUEST_MAX_BYTES}`,
      `/fugue.workitems.v1.WorkItemService/SetLocalStatus unary ${WORKITEM_REQUEST_MAX_BYTES}`,
      `/fugue.workitems.v1.WorkItemService/ArchiveWorkItem unary ${WORKITEM_REQUEST_MAX_BYTES}`,
      `/fugue.workitems.v1.WorkItemService/RestoreWorkItem unary ${WORKITEM_REQUEST_MAX_BYTES}`,
      `/fugue.workitems.v1.WorkItemService/RefreshWorkItems unary ${WORKITEM_REQUEST_MAX_BYTES}`,
      `/fugue.lang.v1.LangService/ListLanguageServers unary ${LANG_REQUEST_MAX_BYTES}`,
      `/fugue.lang.v1.LangService/SetLanguageConsent unary ${LANG_REQUEST_MAX_BYTES}`,
      `/fugue.lang.v1.LangService/SyncDocument unary ${LANG_REQUEST_MAX_BYTES}`,
      `/fugue.lang.v1.LangService/GoToDefinition unary ${LANG_REQUEST_MAX_BYTES}`,
      `/fugue.ssh.v1.SshConfigService/List unary ${SSH_REQUEST_MAX_BYTES}`,
      `/fugue.ssh.v1.SshConfigService/Get unary ${SSH_REQUEST_MAX_BYTES}`,
      `/fugue.ssh.v1.SshConfigService/Save unary ${SSH_REQUEST_MAX_BYTES}`,
      `/fugue.ssh.v1.SshConfigService/Delete unary ${SSH_REQUEST_MAX_BYTES}`,
      `/fugue.ssh.v1.SshConfigService/Duplicate unary ${SSH_REQUEST_MAX_BYTES}`,
      `/fugue.ssh.v1.SshConfigService/ImportCandidates unary ${SSH_REQUEST_MAX_BYTES}`,
      `/fugue.ssh.v1.SshConfigService/Test stream ${SSH_REQUEST_MAX_BYTES}`,
      `/fugue.ssh.v1.SshConfigService/TrustHostKey unary ${SSH_REQUEST_MAX_BYTES}`,
      `/fugue.ssh.v1.SshConfigService/ProvideSecret unary ${SSH_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/ListCollections unary ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/GetRequest unary ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/SaveRequest unary ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/DeleteRequest unary ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/MoveRequest unary ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/ListEnvironments unary ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/SaveEnvironment unary ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/DeleteEnvironment unary ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/SetActiveEnvironment unary ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/GetActiveEnvironment unary ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/Send stream ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/Cancel unary ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/ListSecretBindings unary ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.apiclient.v1.ApiClientService/ApproveSecretBinding unary ${API_CLIENT_REQUEST_MAX_BYTES}`,
      `/fugue.uiactions.v1.UiActionsService/MuteUISession unary ${UIACTIONS_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/ListConnections unary ${DATABASE_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/SaveConnection unary ${DATABASE_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/DeleteConnection unary ${DATABASE_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/DuplicateConnection unary ${DATABASE_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/ParseConnectionURL unary ${DATABASE_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/TestConnection stream ${DATABASE_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/ListDatabases unary ${DATABASE_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/ProvidePassword unary ${DATABASE_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/ListSchemas unary ${DATABASE_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/ListObjects unary ${DATABASE_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/RefreshSchema unary ${DATABASE_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/OpenSession unary ${DATABASE_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/CloseSession unary ${DATABASE_REQUEST_MAX_BYTES}`,
      `/fugue.database.v1.DatabaseService/ExportResult unary ${DATABASE_QUERY_REQUEST_MAX_BYTES}`,
      ...[
        "DescribeTable",
        "TableDdl",
        "BrowseTable",
        "CountRows",
        "FetchPage",
        "FetchCell",
        "CancelQuery",
        "RunQuery",
        "TransactionState",
        "Commit",
        "Rollback",
        "ListHistory",
        "CompletionSnapshot",
      ].map((m) => `/fugue.database.v1.DatabaseService/${m} unary ${DATABASE_QUERY_REQUEST_MAX_BYTES}`),
    ]);
    // One request limit for all methods is the weakness this replaces.
    expect(checkRequest(`${HOST}/HostStatus`, "unary", 17)).toBe("request_too_large");
    expect(checkRequest(`${HOST}/Subscribe`, "stream", 1024)).toBeNull();
    expect(checkRequest(`${HOST}/Subscribe`, "stream", 1025)).toBe("request_too_large");
  });

  it("lists ExportResult but never RegisterExportGrant: only the main process may register the file a save dialog chose (FUG-306)", () => {
    const db = "/fugue.database.v1.DatabaseService";
    expect(checkRequest(`${db}/ExportResult`, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(`${db}/ExportResult`, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
    expect(checkRequest(`${db}/RegisterExportGrant`, "unary", 10)).toBe("not_allowlisted");
    expect(ALLOWED_RULES.some((r) => r.method === DatabaseService.method.registerExportGrant)).toBe(false);
  });

  it("limits an Answer to the host's interaction read cap: a maximum secret fits, one byte more does not", () => {
    const answer = "/fugue.interaction.v1.InteractionService/Answer";
    expect(INTERACTION_REQUEST_MAX_BYTES).toBe(128 * 1024);
    expect(checkRequest(answer, "unary", INTERACTION_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(answer, "unary", INTERACTION_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
    // 64 KiB is the largest secret value (interaction §9); the cap leaves room beside it.
    expect(checkRequest(answer, "unary", 64 * 1024 + 4096)).toBeNull();
  });

  it("matches the host's 16 KiB read cap for TaskService: a 4 KiB post fits, one byte over the cap does not", () => {
    expect(TASKS_REQUEST_MAX_BYTES).toBe(16384);
    const post = "/fugue.tasks.v1.TaskService/PostChannelMessage";
    expect(checkRequest(post, "unary", 4096 + 512)).toBeNull();
    expect(checkRequest(post, "unary", TASKS_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(post, "unary", TASKS_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
    // The vendor session tools and any unlisted TaskService method stay shut.
    expect(checkRequest("/fugue.tasks.v1.TaskService/DeleteTeam", "unary", 0)).toBe("not_allowlisted");
  });

  it("matches the host's read caps for the vendor and workspace services", () => {
    expect(VENDOR_REQUEST_MAX_BYTES).toBe(1048576);
    expect(VENDOR_INPUT_MAX_BYTES).toBe(27262976);
    expect(WORKSPACE_REQUEST_MAX_BYTES).toBe(262144);
    const send = "/fugue.vendors.v1.VendorService/Send";
    expect(checkRequest(send, "unary", VENDOR_INPUT_MAX_BYTES)).toBeNull();
    expect(checkRequest("/fugue.vendors.v1.VendorService/StartSession", "unary", VENDOR_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
  });

  it.each([
    ["/fugue.vault.v1.VaultService/Setup", VAULT_REQUEST_MAX_BYTES],
    ["/fugue.vault.v1.VaultService/Unlock", VAULT_REQUEST_MAX_BYTES],
    ["/fugue.vault.v1.VaultService/UnlockWithRecovery", VAULT_REQUEST_MAX_BYTES],
    ["/fugue.vault.v1.VaultService/Lock", VAULT_REQUEST_MAX_BYTES],
    ["/fugue.secrets.v1.SecretService/PutSecret", SECRET_REQUEST_MAX_BYTES],
    ["/fugue.secrets.v1.SecretService/DeleteSecret", SECRET_REQUEST_MAX_BYTES],
  ])("caps %s at the host's read cap (FUG-146)", (path, cap) => {
    expect(checkRequest(path, "unary", cap)).toBeNull();
    expect(checkRequest(path, "unary", cap + 1)).toBe("request_too_large");
    expect(checkRequest(path, "stream", 0)).toBe("kind_mismatch");
  });

  it.each([
    "CreateWorkspace",
    "GetEffectiveConfig",
    "ValidateConfig",
    "UpdateWorkspaceConfig",
    "PatchWorkspaceConfig",
    "ConfirmWorkspaceConfig",
    "RejectWorkspaceConfig",
    "AddRoot",
    "RemoveRoot",
    "UpdateRoot",
    "DeleteWorkspace",
  ])("caps WorkspaceService %s at the host's read cap (FUG-148)", (name) => {
    const path = `/fugue.workspace.v1.WorkspaceService/${name}`;
    expect(checkRequest(path, "unary", WORKSPACE_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(path, "unary", WORKSPACE_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
    expect(checkRequest(path, "stream", 0)).toBe("kind_mismatch");
  });

  it("allows the editor's file calls at the host's caps (FUG-264)", () => {
    expect(WORKSPACE_FILE_REQUEST_MAX_BYTES).toBe(1114112);
    const read = "/fugue.workspace.v1.WorkspaceService/ReadWorkspaceFile";
    expect(checkRequest(read, "unary", WORKSPACE_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(read, "unary", WORKSPACE_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
    for (const name of ["WriteWorkspaceFile", "SetOpenFiles", "CreateWorkspaceFile"]) {
      const path = `/fugue.workspace.v1.WorkspaceService/${name}`;
      expect(checkRequest(path, "unary", WORKSPACE_FILE_REQUEST_MAX_BYTES)).toBeNull();
      expect(checkRequest(path, "unary", WORKSPACE_FILE_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
      expect(checkRequest(path, "stream", 0)).toBe("kind_mismatch");
    }
  });

  it("allows FindWorkspaceFiles at the workspace cap, not the editor cap (FUG-267)", () => {
    const find = "/fugue.workspace.v1.WorkspaceService/FindWorkspaceFiles";
    expect(checkRequest(find, "unary", WORKSPACE_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(find, "unary", WORKSPACE_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
    expect(checkRequest(find, "stream", 0)).toBe("kind_mismatch");
  });

  it("allows ListWorkspaceDir at the workspace cap (FUG-246)", () => {
    const listDir = "/fugue.workspace.v1.WorkspaceService/ListWorkspaceDir";
    expect(checkRequest(listDir, "unary", WORKSPACE_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(listDir, "unary", WORKSPACE_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
    expect(checkRequest(listDir, "stream", 0)).toBe("kind_mismatch");
  });

  it.each([
    "ListWorkItems",
    "GetWorkItem",
    "CreateLocalWorkItem",
    "LinkWorkItem",
    "DismissLink",
    "SetWorkItemRoots",
    "UpdateSteps",
    "UpdateNote",
    "SetLocalStatus",
    "ArchiveWorkItem",
    "RestoreWorkItem",
    "RefreshWorkItems",
  ])("allows WorkItemService %s at the host's read cap (FUG-212)", (name) => {
    const path = `/fugue.workitems.v1.WorkItemService/${name}`;
    expect(checkRequest(path, "unary", WORKITEM_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(path, "unary", WORKITEM_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
    expect(checkRequest(path, "stream", 0)).toBe("kind_mismatch");
  });

  it.each(["ListLanguageServers", "SetLanguageConsent", "SyncDocument", "GoToDefinition"])(
    "allows LangService %s at the host's read cap: a 1 MiB buffer fits, one byte over the cap does not (FUG-268)",
    (name) => {
      const path = `/fugue.lang.v1.LangService/${name}`;
      expect(LANG_REQUEST_MAX_BYTES).toBe(1024 * 1024 + 64 * 1024);
      expect(checkRequest(path, "unary", 1024 * 1024 + 1024)).toBeNull();
      expect(checkRequest(path, "unary", LANG_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
      expect(checkRequest(path, "stream", 0)).toBe("kind_mismatch");
    },
  );

  it("allows ReadLocalImage at the workspace read cap and nothing wider (FUG-156)", () => {
    const path = "/fugue.workspace.v1.WorkspaceService/ReadLocalImage";
    expect(checkRequest(path, "unary", 1024)).toBeNull();
    expect(checkRequest(path, "unary", WORKSPACE_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
    expect(checkRequest(path, "stream", 0)).toBe("kind_mismatch");
  });

  it("limits the app state requests to the host's read cap: a 64 KiB layout fits, one byte over the cap does not", () => {
    const put = "/fugue.appstate.v1.AppStateService/PutWindow";
    expect(APPSTATE_REQUEST_MAX_BYTES).toBe(98304);
    expect(checkRequest(put, "unary", 64 * 1024 + 1024)).toBeNull();
    expect(checkRequest(put, "unary", APPSTATE_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(put, "unary", APPSTATE_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
  });

  it("enforces tight per-method byte caps and unary call kind for AccountService", () => {
    const base = "/fugue.accounts.v1.AccountService";
    expect(LOGIN_CODE_MAX_BYTES).toBe(1024);
    expect(SUBMIT_LOGIN_CODE_REQUEST_MAX_BYTES).toBe(2048);

    expect(checkRequest(`${base}/ListAccounts`, "unary", 16)).toBeNull();
    expect(checkRequest(`${base}/ListAccounts`, "unary", 17)).toBe("request_too_large");
    expect(checkRequest(`${base}/ListAccounts`, "stream", 0)).toBe("kind_mismatch");

    expect(checkRequest(`${base}/CheckAccounts`, "unary", 64)).toBeNull();
    expect(checkRequest(`${base}/CheckAccounts`, "unary", 65)).toBe("request_too_large");

    expect(checkRequest(`${base}/StartLogin`, "unary", 32)).toBeNull();
    expect(checkRequest(`${base}/StartLogin`, "unary", 33)).toBe("request_too_large");

    expect(checkRequest(`${base}/CancelLogin`, "unary", 32)).toBeNull();
    expect(checkRequest(`${base}/CancelLogin`, "unary", 33)).toBe("request_too_large");

    // 1 KiB code + UUID command_id + login_id fits; one byte above the cap is rejected.
    expect(checkRequest(`${base}/SubmitLoginCode`, "unary", LOGIN_CODE_MAX_BYTES + 256)).toBeNull();
    expect(checkRequest(`${base}/SubmitLoginCode`, "unary", SUBMIT_LOGIN_CODE_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(`${base}/SubmitLoginCode`, "unary", SUBMIT_LOGIN_CODE_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
    expect(checkRequest(`${base}/SubmitLoginCode`, "stream", 0)).toBe("kind_mismatch");
  });

  it("refuses every method of the listed services that is not itself listed", () => {
    for (const service of [
      AccountService,
      AppStateService,
      HostService,
      TranscriptService,
      InteractionService,
      MemoryService,
      SecretService,
      VaultService,
      VendorService,
      WorkItemService,
      WorkspaceService,
    ]) {
      for (const method of service.methods) {
        const listed = ALLOWED_RULES.some((r) => r.method === method);
        const verdict = checkRequest(procedureOf(method), method.methodKind === "unary" ? "unary" : "stream", 0);
        expect(verdict === null).toBe(listed);
      }
    }
  });

  it("finds the method of an allowed path only", () => {
    expect(methodOf(`${HOST}/HostStatus`)?.name).toBe("HostStatus");
    expect(methodOf(`${HOST}/Hello`)).toBeUndefined();
  });

  it("includes every Connect RPC method referenced from renderer/data/ (FUG-212 guard)", () => {
    const servicesByName = new Map(
      [
        AccountService,
        ApiClientService,
        AppStateService,
        DatabaseService,
        HostService,
        InteractionService,
        LangService,
        SshConfigService,
        UiActionsService,
        MemoryService,
        SecretService,
        TaskService,
        TranscriptService,
        VaultService,
        VendorService,
        WorkItemService,
        WorkspaceService,
      ].map((svc) => [svc.typeName.split(".").pop() ?? svc.typeName, svc]),
    );

    const dataDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../renderer/data");
    const files = fs
      .readdirSync(dataDir)
      .filter((name) => name.endsWith(".ts") && !name.endsWith(".test.ts"))
      .map((name) => path.join(dataDir, name));

    const missing: string[] = [];
    for (const file of files) {
      const src = fs.readFileSync(file, "utf8");
      const clientVars = new Map<string, string>();
      for (const m of src.matchAll(/\b(\w+)\s*:\s*Client<typeof\s+(\w+)>/g)) {
        if (m[1] && m[2]) clientVars.set(m[1], m[2]);
      }
      for (const m of src.matchAll(/\bconst\s+(\w+)\s*=\s*createClient\(\s*(\w+)\s*,/g)) {
        if (m[1] && m[2]) clientVars.set(m[1], m[2]);
      }

      for (const [varName, svcName] of clientVars) {
        const svc = servicesByName.get(svcName);
        if (!svc) {
          // A service the renderer calls but this list does not know would pass unchecked, as LangService did (FUG-268).
          missing.push(`${path.basename(file)}: ${svcName} is not in the service list of this test`);
          continue;
        }
        const callRe = new RegExp(`\\b${varName}\\.([a-zA-Z0-9_]+)\\s*\\(`, "g");
        for (const call of src.matchAll(callRe)) {
          const methodKey = call[1];
          if (!methodKey) continue;
          const desc = (svc.method as Record<string, (typeof ALLOWED_RULES)[number]["method"] | undefined>)[methodKey];
          if (!desc) continue;
          if (!ALLOWED_RULES.some((r) => r.method === desc)) {
            missing.push(`${path.basename(file)}: ${procedureOf(desc)}`);
          }
        }
      }
    }

    expect(missing).toEqual([]);
  });
});

describe("API client (FUG-351)", () => {
  it("allows the file and environment RPCs under the host's one limit and refuses a larger request", () => {
    const base = "/fugue.apiclient.v1.ApiClientService";
    expect(API_CLIENT_REQUEST_MAX_BYTES).toBe((1 << 20) + 64 * 1024);
    expect(checkRequest(`${base}/SaveRequest`, "unary", API_CLIENT_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(`${base}/SaveRequest`, "unary", API_CLIENT_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
  });

  it("keeps PreviewRequest shut, as unary or as a stream, until the screen that calls it exists", () => {
    const base = "/fugue.apiclient.v1.ApiClientService";
    expect(ApiClientService.method.previewRequest.name).toBe("PreviewRequest");
    expect(checkRequest(`${base}/PreviewRequest`, "unary", 1)).toBe("not_allowlisted");
    expect(checkRequest(`${base}/PreviewRequest`, "stream", 1)).toBe("not_allowlisted");
  });
});

describe("SSH configurations (FUG-287)", () => {
  it("allows Test only as a stream and every other method only as unary, at the host's 64 KiB cap", () => {
    const base = "/fugue.ssh.v1.SshConfigService";
    expect(SSH_REQUEST_MAX_BYTES).toBe(64 * 1024);
    expect(checkRequest(`${base}/Test`, "stream", SSH_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(`${base}/Test`, "unary", 10)).toBe("kind_mismatch");
    expect(checkRequest(`${base}/Save`, "unary", SSH_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(`${base}/Save`, "unary", SSH_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
    expect(checkRequest(`${base}/ProvideSecret`, "stream", 10)).toBe("kind_mismatch");
  });
});

describe("Database connections and catalog (FUG-291)", () => {
  const base = "/fugue.database.v1.DatabaseService";
  it("allows TestConnection only as a stream, every other listed method only as unary, at the host's 256 KiB cap", () => {
    expect(DATABASE_REQUEST_MAX_BYTES).toBe(256 * 1024);
    expect(checkRequest(`${base}/TestConnection`, "stream", DATABASE_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(`${base}/TestConnection`, "unary", 10)).toBe("kind_mismatch");
    expect(checkRequest(`${base}/SaveConnection`, "unary", DATABASE_REQUEST_MAX_BYTES)).toBeNull();
    expect(checkRequest(`${base}/SaveConnection`, "unary", DATABASE_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
    expect(checkRequest(`${base}/ListObjects`, "unary", 1024)).toBeNull();
  });

  it("opens the workbench's and the SQL file's query RPCs at the host's 1 MiB read cap, the session pair at 256 KiB, and keeps the rest shut", () => {
    expect(DATABASE_QUERY_REQUEST_MAX_BYTES).toBe(1024 * 1024 + 64 * 1024);
    const queryCalls = [
      "BrowseTable",
      "CountRows",
      "FetchPage",
      "FetchCell",
      "CancelQuery",
      "DescribeTable",
      "TableDdl",
      // The SQL file (FUG-293): a run takes up to 1 MiB of SQL, the rest share the host's one read cap.
      "RunQuery",
      "TransactionState",
      "Commit",
      "Rollback",
      "ListHistory",
      "CompletionSnapshot",
    ];
    for (const name of queryCalls) {
      expect(checkRequest(`${base}/${name}`, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES)).toBeNull();
      expect(checkRequest(`${base}/${name}`, "unary", DATABASE_QUERY_REQUEST_MAX_BYTES + 1)).toBe("request_too_large");
      expect(checkRequest(`${base}/${name}`, "stream", 10)).toBe("kind_mismatch");
    }
    // By path, not by name: other services have a CloseSession and a Commit of their own.
    const listed = new Set(ALLOWED_RULES.map((r) => procedureOf(r.method)));
    const shut = DatabaseService.methods.filter((m) => !listed.has(procedureOf(m))).map((m) => m.name);
    // No screen calls these; RegisterExportGrant is the main process's own call.
    for (const name of ["RegisterExportGrant", "ClearHistory", "GetConnection"]) {
      expect(shut).toContain(name);
    }
    for (const name of shut) expect(checkRequest(`${base}/${name}`, "unary", 0)).toBe("not_allowlisted");
  });
});

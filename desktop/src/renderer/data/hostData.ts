// HostData: the data layer's one object. It owns the query client and the live
// store, wires the connection manager's topic updates into the store, and
// offers the reads and writes the hooks (and tests) call. It has no React in
// it; hooks.ts and HostDataProvider.tsx are the React side.

import { createClient, type Transport } from "@connectrpc/connect";
import { QueryClient } from "@tanstack/react-query";
import { AccountService } from "../../gen/fugue/accounts/v1/accounts_pb";
import { ApiClientService } from "../../gen/fugue/apiclient/v1/apiclient_pb";
import { AppStateService } from "../../gen/fugue/appstate/v1/appstate_pb";
import { DatabaseService } from "../../gen/fugue/database/v1/database_pb";
import { InteractionService } from "../../gen/fugue/interaction/v1/interaction_pb";
import { LangService } from "../../gen/fugue/lang/v1/lang_pb";
import { MemoryService } from "../../gen/fugue/memory/v1/memory_pb";
import { SecretService } from "../../gen/fugue/secrets/v1/secrets_pb";
import { SshConfigService } from "../../gen/fugue/ssh/v1/ssh_pb";
import { TaskService } from "../../gen/fugue/tasks/v1/tasks_pb";
import { TranscriptService } from "../../gen/fugue/transcript/v1/transcript_pb";
import { UiActionsService } from "../../gen/fugue/uiactions/v1/uiactions_pb";
import { VaultService } from "../../gen/fugue/vault/v1/vault_pb";
import { VendorService } from "../../gen/fugue/vendors/v1/vendors_pb";
import { WorkItemService } from "../../gen/fugue/workitems/v1/workitems_pb";
import { WorkspaceService } from "../../gen/fugue/workspace/v1/workspace_pb";
import type { HostConnectionManager } from "../rpc/hostConnection";
import { type AccountsActions, createAccountsActions } from "./accountsActions";
import { type AgentUiData, createAgentUiData } from "./agentUiData";
import { type ApiClientActions, createApiClientActions } from "./apiClientActions";
import { withApiClientInvalidation } from "./apiClientCache";
import { createAppStateActions } from "./appStateActions";
import { type ComposerActions, createComposerActions } from "./composerActions";
import type { VendorSessionVM } from "./composerTypes";
import { createDatabaseActions, type DbActions } from "./databaseActions";
import { invalidateDatabase, withDatabaseInvalidation } from "./databaseCache";
import { createDbExportActions, type DbExportActions } from "./databaseExportActions";
import { createDatabaseQueryActions, type DbQueryActions } from "./databaseQueryActions";
import { createDatabaseRunActions, type DbRunActions } from "./databaseRunActions";
import { createFailureActions, type FailureActions } from "./failureActions";
import { createInteractionActions, type InteractionActions } from "./interactionActions";
import { createLangActions, type LangActions } from "./lang";
import { createLiveStore, type LiveStore } from "./liveStore";
import { createLocalFileReader } from "./localFile";
import { createLocalImageReader } from "./localImage";
import { createMemoryActions, type MemoryActions } from "./memoryActions";
import { withMemoryInvalidation } from "./memoryCache";
import { createPreferencesActions, type PreferencesActions } from "./preferencesActions";
import { queryKeys } from "./queryKeys";
import { type CursorStorage, createReadCursors, type ReadCursors } from "./readCursors";
import { patchSessionActivity } from "./sessionActivity";
import { createSshActions, type SshActions } from "./sshActions";
import { invalidateSsh, withSshInvalidation } from "./sshCache";
import { CHANNEL_PAGE_LIMIT, createTeamActions, type TeamActions } from "./teamActions";
import { channelOf, createTeamStore, type TeamStore } from "./teamStore";
import {
  routeTopicUpdate,
  type TeamChannelChange,
  TOPIC_INTERACTION,
  TOPIC_LOGIN,
  TOPIC_QUOTA,
  TOPIC_SECRETS,
  TOPIC_SSH,
  TOPIC_VAULT,
  TOPIC_VENDOR_SESSIONS,
  TOPIC_WORKITEMS,
  TOPIC_WORKSPACE_FILES,
  TOPIC_WORKSPACES,
  teamTopic,
  transcriptDeltaTopic,
  transcriptTopic,
} from "./topicRouter";
import { createTranscriptLoader, type TranscriptLoader } from "./transcriptLoader";
import { createVaultActions, type VaultActions } from "./vaultActions";
import { invalidateSecrets, invalidateVaultStatus } from "./vaultCache";
import { createWindowLayoutStore, type WindowLayoutStore, type WindowLocks } from "./windowLayout";
import { createWorkItemsActions, type WorkItemsActions } from "./workitemsActions";
import { createWorkspaceActions, type WorkspaceActions } from "./workspaceActions";
import { invalidatePreferences, invalidateWorkspaces, withWorkspaceInvalidation } from "./workspaceCache";
import {
  createFileWatch,
  createOpenFilesRegistry,
  createWorkspaceFileEditor,
  type FileWatch,
  type FileWatchEvent,
  type OpenFilesRegistry,
  type WorkspaceFileEditor,
} from "./workspaceFiles";

export interface HostDataOptions {
  readonly transport: Transport;
  readonly manager: HostConnectionManager;
  readonly queryClient?: QueryClient;
  /** Where this window claims its layout record; the browser's Web Locks when unset. */
  readonly windowLocks?: WindowLocks;
  /** Optional command_id generator for SubmitLoginCode (defaults to crypto.randomUUID). */
  readonly newLoginCodeCommandId?: () => string;
  /** Where the team threads' read positions are kept; the window's `localStorage` when unset. */
  readonly readCursorStorage?: CursorStorage;
  /** Whether this window handles an agent request. The preload bridge when unset; previews and tests pass their own. */
  readonly agentUiClaim?: (requestId: string) => Promise<boolean>;
  /** Called with an update that could not be decoded; the update is skipped. */
  readonly onDecodeError?: (topic: string, error: unknown) => void;
}

/** The team proposal card and the team board (fugue.tasks.v1). */
export interface TeamData {
  readonly actions: TeamActions;
  readonly store: TeamStore;
  readonly cursors: ReadCursors;
  /** Subscribes to a team's `team:<id>` topic while at least one view holds the watch; the last release drops the team's lines. */
  watch(teamId: string): () => void;
  /** Reads the newest page again and merges it: sealed lines open after an unlock. */
  reloadChannel(teamId: string): Promise<void>;
  /** Reads the page before the oldest held line; rejects with a `TeamFailure`. */
  loadOlder(teamId: string): Promise<void>;
}

export interface HostData {
  readonly queryClient: QueryClient;
  readonly store: LiveStore;
  readonly accounts: AccountsActions;
  readonly interactions: InteractionActions;
  readonly transcripts: TranscriptLoader;
  readonly transport: Transport;
  readonly composer: ComposerActions;
  /** The vault and the secret store (fugue.vault.v1, fugue.secrets.v1). */
  readonly vault: VaultActions;
  /** SSH configurations (fugue.ssh.v1): every write marks the lists stale. */
  readonly ssh: SshActions;
  /** The API client's collections and environments (fugue.apiclient.v1, FUG-351): every write marks the reads stale. */
  readonly apiClient: ApiClientActions;
  /** Database connections and their catalog (fugue.database.v1): every write marks the reads stale. */
  readonly database: DbActions;
  /** The database export (fugue.database.v1, FUG-306): the save dialog's grant, a session to read through, and ExportResult. */
  readonly databaseExport: DbExportActions;
  /** The table workbench's calls: structure, sessions, browse, count and paging (FUG-292). */
  readonly databaseQuery: DbQueryActions;
  /** Running SQL from a file: RunQuery, the transaction, history and completion (FUG-293). */
  readonly databaseRun: DbRunActions;
  /** This window's saved layout (fugue.appstate.v1). */
  readonly windowLayout: WindowLayoutStore;
  /** Workspace dialogs and settings: every successful write marks the workspace reads stale. */
  readonly workspaces: WorkspaceActions;
  /** Reads one local image the transcript names, through the host (FUG-156). Rejects with a `LocalImageError`. */
  readonly localImages: ReturnType<typeof createLocalImageReader>;
  /** Reads one local file or folder a file reference names, through the host (FUG-261). Rejects with a `LocalFileError`. */
  readonly localFiles: ReturnType<typeof createLocalFileReader>;
  /** The lite editor's host side (FUG-264): the extended read, the conditional save, the open-file set and the change events. */
  /** Go to definition through the language servers installed on the machine (FUG-268). */
  readonly lang: LangActions;
  readonly workspaceFiles: { readonly editor: WorkspaceFileEditor; readonly watch: FileWatch; readonly openFiles: OpenFilesRegistry };
  /** The app preferences document (fugue.appstate.v1). */
  readonly preferences: PreferencesActions;
  /** Failure UX recovery actions: detached session Resume/Close and unknown task recovery (FUG-149). */
  readonly failure: FailureActions;
  /** Team proposals and the team board. */
  readonly teams: TeamData;
  /** The task hub: work items, links, checklists and notes (fugue.workitems.v1). */
  readonly workitems: WorkItemsActions;
  /** Workspace memory: entries, history and import/export (fugue.memory.v1). */
  readonly memory: MemoryActions;
  /** The agent-driven screens: requests from the `ui` topic, and the mute call. */
  readonly agentUi: AgentUiData;
  /** Starts feeding the store from the connection manager. Returns the stop function. */
  start(): () => void;
  /**
   * Subscribes to a session's transcript topics while at least one view holds
   * the watch. Returns the release function; the last release removes the
   * session's state, since nothing keeps it current any more.
   */
  watchTranscript(session: string): () => void;
}

export function createQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      // Unary reads fail fast: the connection manager owns reconnecting, and the
      // views show the error and let the user retry.
      queries: { retry: false, refetchOnWindowFocus: false },
      mutations: { retry: false },
    },
  });
}

export function createHostData({
  transport,
  manager,
  queryClient = createQueryClient(),
  windowLocks,
  newLoginCodeCommandId,
  readCursorStorage,
  agentUiClaim,
  onDecodeError,
}: HostDataOptions): HostData {
  // A list a draft pane may need long after the session pane that read it is closed.
  queryClient.setQueryDefaults(queryKeys.seenCommandsAll, { gcTime: Number.POSITIVE_INFINITY });
  const store = createLiveStore();
  const refreshAccounts = () => void queryClient.invalidateQueries({ queryKey: queryKeys.accounts });
  const refreshPending = () => void queryClient.invalidateQueries({ queryKey: queryKeys.pendingInteractions });
  const accounts = createAccountsActions({ client: createClient(AccountService, transport), store, newCommandId: newLoginCodeCommandId });
  const interactions = createInteractionActions({ client: createClient(InteractionService, transport), store, refresh: refreshPending });
  const transcripts = createTranscriptLoader({ client: createClient(TranscriptService, transport), store, queryClient });
  const vendorsClient = createClient(VendorService, transport);
  const composer = createComposerActions({ vendors: vendorsClient, workspaces: createClient(WorkspaceService, transport) });
  const vault = createVaultActions({ vault: createClient(VaultService, transport), secrets: createClient(SecretService, transport) });
  const refreshSessions = () => {
    void queryClient.invalidateQueries({ queryKey: queryKeys.vendorSessions });
    // A session change may carry a new command list. Mark it stale without asking: the menu asks when it opens.
    void queryClient.invalidateQueries({ queryKey: queryKeys.sessionCommandsAll, refetchType: "none" });
  };
  const failure = createFailureActions({
    vendors: vendorsClient,
    tasks: createClient(TaskService, transport),
    onSessionsChanged: refreshSessions,
  });
  const appState = createClient(AppStateService, transport);
  const workspaces = withWorkspaceInvalidation(createWorkspaceActions(createClient(WorkspaceService, transport)), queryClient);
  const rawPreferences = createPreferencesActions(appState);
  const preferences: PreferencesActions = {
    get: rawPreferences.get,
    async put(doc, expectedRevision) {
      const revision = await rawPreferences.put(doc, expectedRevision);
      invalidatePreferences(queryClient);
      return revision;
    },
  };
  const windowLayout = createWindowLayoutStore({
    actions: createAppStateActions(appState),
    locks: windowLocks ?? (typeof navigator !== "undefined" ? (navigator.locks as WindowLocks | undefined) : undefined),
  });
  const teamActions = createTeamActions(createClient(TaskService, transport));
  const teamStore = createTeamStore();
  const cursors = createReadCursors(readCursorStorage ?? browserStorage());
  const teamWatches = new Map<string, number>();
  // A page that was asked for before a watch was released or the host was reset belongs to a channel that is gone; it is dropped, not stored.
  const teamEpochs = new Map<string, number>();
  let hostEpoch = 0;
  const epochOf = (teamId: string) => `${hostEpoch}:${teamEpochs.get(teamId) ?? 0}`;
  const refreshTeams = () => void queryClient.invalidateQueries({ queryKey: queryKeys.teamsAll });
  const teams: TeamData = {
    actions: teamActions,
    store: teamStore,
    cursors,
    watch(teamId) {
      const held = teamWatches.get(teamId) ?? 0;
      teamWatches.set(teamId, held + 1);
      if (held === 0) manager.addTopic(teamTopic(teamId));
      let released = false;
      return () => {
        if (released) return;
        released = true;
        const left = (teamWatches.get(teamId) ?? 1) - 1;
        if (left > 0) {
          teamWatches.set(teamId, left);
          return;
        }
        teamWatches.delete(teamId);
        teamEpochs.set(teamId, (teamEpochs.get(teamId) ?? 0) + 1);
        manager.removeTopic(teamTopic(teamId));
        teamStore.getState().release(teamId);
      };
    },
    async reloadChannel(teamId) {
      const epoch = epochOf(teamId);
      const page = await teamActions.pageChannel(teamId, 0);
      if (epoch === epochOf(teamId)) teamStore.getState().refreshed(teamId, page);
    },
    async loadOlder(teamId) {
      const held = channelOf(teamStore.getState(), teamId);
      const first = held.lines[0];
      if (held.historyEnd || !first) return;
      const epoch = epochOf(teamId);
      const page = await teamActions.pageChannel(teamId, first.channelSeq);
      if (epoch === epochOf(teamId)) teamStore.getState().paged(teamId, page, CHANNEL_PAGE_LIMIT);
    },
  };
  const agentUi = createAgentUiData(manager, createClient(UiActionsService, transport), agentUiClaim);
  const watches = new Map<string, number>();
  const refreshWorkspaces = () => invalidateWorkspaces(queryClient);
  // A locked vault withholds the details of every configuration, so a vault change re-reads the SSH lists too.
  const refreshSsh = () => {
    void invalidateSsh(queryClient);
    // A locked vault withholds the connections too, so a vault change re-reads them.
    void invalidateDatabase(queryClient);
  };
  const refreshVault = () => {
    invalidateVaultStatus(queryClient);
    refreshSsh();
  };
  const refreshSecrets = () => invalidateSecrets(queryClient);
  const refreshWorkItems = () => void queryClient.invalidateQueries({ queryKey: queryKeys.workitemsAll });
  const refreshMemory = () => void queryClient.invalidateQueries({ queryKey: queryKeys.memoryAll });

  const fileEditor = createWorkspaceFileEditor(createClient(WorkspaceService, transport));
  const fileWatch = createFileWatch();
  // One id for this page: the host keys the open-file list by window and drops it when the connection closes.
  const windowId = crypto.randomUUID();
  const openFiles = createOpenFilesRegistry((files) => fileEditor.setOpenFiles(windowId, files));

  const hooks = {
    transcriptSnapshotApplied: (session: string) => void transcripts.loadNewest(session),
    interactionsResynced: refreshPending,
    accountsResynced: refreshAccounts,
    vendorSessionsChanged: refreshSessions,
    vendorSessionActivity: (sessionId: string, activity: string, thinkingTokens: number, subagentParentItemId = "", subagentEvents = 0, backgroundAgents = 0) =>
      queryClient.setQueryData<readonly VendorSessionVM[]>(queryKeys.vendorSessions, (old) =>
        patchSessionActivity(old, sessionId, activity, thinkingTokens, subagentParentItemId, subagentEvents, backgroundAgents),
      ),
    workspacesChanged: refreshWorkspaces,
    vaultChanged: refreshVault,
    secretsChanged: refreshSecrets,
    sshChanged: refreshSsh,
    workitemsChanged: refreshWorkItems,
    teamChannel: (team: string, change: TeamChannelChange) => {
      const live = teamStore.getState();
      if (change.kind === "snapshot") live.snapshot(team, change.lines);
      else if (change.kind === "appended") live.appended(team, change.line);
      // Any word from the topic means the read model moved; read it again. A usage signal moves nothing else, so the team list stays.
      void queryClient.invalidateQueries({ queryKey: queryKeys.team(team) });
      if (change.kind !== "usage") void queryClient.invalidateQueries({ queryKey: queryKeys.teams });
    },
    workspaceFileEvent: (event: FileWatchEvent) => fileWatch.emit(event),
    agentUiRequest: agentUi.accept,
    decodeFailed: (topic: string, error: unknown) => onDecodeError?.(topic, error),
  };

  return {
    queryClient,
    store,
    accounts,
    interactions,
    transcripts,
    transport,
    composer,
    vault,
    ssh: withSshInvalidation(createSshActions(createClient(SshConfigService, transport)), queryClient),
    apiClient: withApiClientInvalidation(createApiClientActions(createClient(ApiClientService, transport)), queryClient),
    database: withDatabaseInvalidation(createDatabaseActions(createClient(DatabaseService, transport)), queryClient),
    databaseExport: createDbExportActions(createClient(DatabaseService, transport), () =>
      typeof window === "undefined" ? undefined : window.fugue?.databaseExport,
    ),
    databaseQuery: createDatabaseQueryActions(createClient(DatabaseService, transport)),
    databaseRun: createDatabaseRunActions(createClient(DatabaseService, transport)),
    windowLayout,
    workspaces,
    localImages: createLocalImageReader(createClient(WorkspaceService, transport)),
    localFiles: createLocalFileReader(createClient(WorkspaceService, transport)),
    lang: createLangActions(createClient(LangService, transport)),
    workspaceFiles: { editor: fileEditor, watch: fileWatch, openFiles },
    preferences,
    failure,
    teams,
    agentUi,
    workitems: createWorkItemsActions(createClient(WorkItemService, transport)),
    memory: withMemoryInvalidation(createMemoryActions(createClient(MemoryService, transport)), queryClient),

    start() {
      manager.addTopic(TOPIC_INTERACTION);
      manager.addTopic(TOPIC_QUOTA);
      manager.addTopic(TOPIC_LOGIN);
      manager.addTopic(TOPIC_VENDOR_SESSIONS);
      manager.addTopic(TOPIC_WORKSPACES);
      manager.addTopic(TOPIC_VAULT);
      manager.addTopic(TOPIC_SECRETS);
      manager.addTopic(TOPIC_SSH);
      manager.addTopic(TOPIC_WORKITEMS);
      manager.addTopic(TOPIC_WORKSPACE_FILES);
      const stopUpdates = manager.onTopicUpdate((update) => routeTopicUpdate(update, store, hooks));
      let connectedBefore = false;
      const stopState = manager.onStateChange((state) => {
        if (state.state === "connected") {
          // The host forgets a window's open files with its connection, and changes during the gap were not seen.
          openFiles.resend();
          if (connectedBefore) fileWatch.emit({ kind: "resync" });
          connectedBefore = true;
        }
        if (state.state !== "connected" || state.incarnationId === store.getState().incarnationId) return;
        // A different host process: everything held belongs to the old one. The
        // topics resubscribe from fresh snapshots and the pages are read again.
        const first = store.getState().incarnationId === null;
        if (!first) manager.forgetCursors();
        store.getState().resetAll(state.incarnationId);
        agentUi.store.getState().reset();
        hostEpoch += 1;
        teamStore.getState().resetAll();
        if (!first) {
          queryClient.removeQueries({ queryKey: ["transcript"] });
          refreshAccounts();
          refreshPending();
          refreshSessions();
          refreshWorkspaces();
          // refreshVault also re-reads the SSH lists, so they need no call of their own here.
          refreshVault();
          refreshSecrets();
          refreshTeams();
          refreshWorkItems();
          refreshMemory();
        }
      });
      return () => {
        stopUpdates();
        stopState();
        manager.removeTopic(TOPIC_INTERACTION);
        manager.removeTopic(TOPIC_QUOTA);
        manager.removeTopic(TOPIC_LOGIN);
        manager.removeTopic(TOPIC_VENDOR_SESSIONS);
        manager.removeTopic(TOPIC_WORKSPACES);
        manager.removeTopic(TOPIC_VAULT);
        manager.removeTopic(TOPIC_SECRETS);
        manager.removeTopic(TOPIC_SSH);
        manager.removeTopic(TOPIC_WORKITEMS);
        manager.removeTopic(TOPIC_WORKSPACE_FILES);
      };
    },

    watchTranscript(session) {
      const held = watches.get(session) ?? 0;
      watches.set(session, held + 1);
      if (held === 0) {
        manager.addTopic(transcriptTopic(session));
        manager.addTopic(transcriptDeltaTopic(session));
      }
      let released = false;
      return () => {
        if (released) return;
        released = true;
        const left = (watches.get(session) ?? 1) - 1;
        if (left > 0) {
          watches.set(session, left);
          return;
        }
        watches.delete(session);
        manager.removeTopic(transcriptTopic(session));
        manager.removeTopic(transcriptDeltaTopic(session));
        store.getState().transcriptReleased(session);
      };
    },
  };
}

function browserStorage(): CursorStorage | undefined {
  try {
    return typeof localStorage === "undefined" ? undefined : localStorage;
  } catch {
    return undefined;
  }
}

// The host data layer's public surface. Views import from here only.

export { EXPORT_FORMAT_INFO, EXPORT_FORMATS, type ExportFormat } from "../../shared/databaseExport";
export { classifyImageSrc, type ImageSrcKind, isPublicImageUrl } from "../../shared/remoteImage";
export { byteOffsetMap, runTarget, type SqlDialect, type SqlStatement, splitStatements, statementAt } from "../../shared/sqlSplit";
export type { AccountsActions } from "./accountsActions";
export { type UseAccountsResult, useAccounts } from "./accountsHooks";
export {
  ACCOUNT_CLI_INSTALLED,
  ACCOUNT_CLI_NOT_INSTALLED,
  ACCOUNT_CLI_UNKNOWN,
  ACCOUNT_LOGIN_LOGGED_IN,
  ACCOUNT_LOGIN_LOGGED_OUT,
  ACCOUNT_LOGIN_UNKNOWN,
  ACCOUNT_STALE_AFTER_MS,
  ACCOUNT_STATE_NEEDS_LOGIN,
  ACCOUNT_STATE_OK,
  ACCOUNT_STATE_PAUSED,
  ACCOUNT_STATE_UNKNOWN,
  type AccountsState,
  type AccountVM,
  accountsList,
  areAccountsStale,
  CHECK_OUTCOME_FAILED,
  CHECK_OUTCOME_NOT_INSTALLED,
  CHECK_OUTCOME_OK,
  CHECK_OUTCOME_TIMED_OUT,
  EXTRA_ACCOUNTS_UNSUPPORTED,
  isLoginActive,
  isRunningLoginState,
  LOGIN_STATE_CANCELLED,
  LOGIN_STATE_FAILED,
  LOGIN_STATE_NEEDS_TERMINAL,
  LOGIN_STATE_STARTED,
  LOGIN_STATE_SUCCEEDED,
  LOGIN_STATE_TIMED_OUT,
  LOGIN_STATE_UNSUPPORTED,
  LOGIN_STATE_WAITING,
  type LoginEntryVM,
  type LoginProgressVM,
  needsAttentionCount,
  newestCheckMs,
  normalizeAccountState,
  QUOTA_STATUS_ALLOWED,
  QUOTA_STATUS_ALLOWED_WARNING,
  QUOTA_STATUS_REJECTED,
  type QuotaWindowVM,
  sanitizeQuotaGate,
} from "./accountsModel";
export { useAgentUiControls, useAgentUiEntry, useAgentUiLatest, useAgentUiWatch } from "./agentUiHooks";
export { AGENT_SCREENS, type AgentRequest, type AgentScreenDef } from "./agentUiModel";
export { type AgentUiEntry, createAgentUiStore } from "./agentUiStore";
export type { ApiClientActions } from "./apiClientActions";
export { type ApiCall, type ApiRead, useActiveEnvironment, useApiCall, useApiCollections, useApiEnvironments, useApiRequestUrls } from "./apiClientHooks";
export {
  API_REQUEST_SUFFIX,
  API_ROOT_DIR,
  type ApiCollectionVM,
  type ApiDuplicateIdVM,
  type ApiEnvironmentListVM,
  type ApiEnvironmentVM,
  type ApiEnvVariableVM,
  ApiFailure,
  type ApiFileIssueVM,
  type ApiFolderVM,
  type ApiRequestSummaryVM,
  apiFailureText,
  classifyApiError,
  failureOfCode,
  type SaveEnvironmentInput,
} from "./apiClientTypes";
export type { ApiRequestActions } from "./apiRequestActions";
export { draftFromRequest, requestFromDraft } from "./apiRequestMappers";
export {
  API_AUTH_TYPES,
  API_BODY_KINDS,
  type ApiAuthType,
  type ApiAuthVM,
  type ApiBodyKind,
  type ApiBodyVM,
  type ApiHeaderVM,
  type ApiKvVM,
  type ApiMultipartVM,
  type ApiRequestDocVM,
  type ApiRequestDraftVM,
  type ApiSecretBindingVM,
  type ApiWarningVM,
  type ApiWarnPromptVM,
  DEFAULT_TIMEOUT_SECONDS,
  type ExchangeEnvelopeVM,
  type ExchangeEventVM,
  type SendInput,
} from "./apiRequestTypes";
export type { SavedWindowVM } from "./appStateActions";
export type { DraftSendState, SendPromptInput } from "./composerHooks";
export {
  type DirRead,
  type DirRef,
  FILE_SEARCH_LIMIT,
  useAuthenticateSessionMcp,
  useBackgroundSessionTask,
  useCancelSessionQueued,
  useContextUsage,
  useContextUsageAutoRefresh,
  useDraftSend,
  useInterruptSession,
  useNewSessionBlock,
  useReconnectSessionMcp,
  useRefreshWorkspaceReads,
  useSeenCommands,
  useSendPrompt,
  useSessionCommands,
  useSessionMcpStatus,
  useSetSessionMode,
  useSetSessionModel,
  useSteerSession,
  useStopSessionTask,
  useSubmitSessionMcpOAuthCallback,
  useToggleSessionMcp,
  useVendorModels,
  useVendorProbes,
  useVendorSessions,
  useWorkspace,
  useWorkspaceDir,
  useWorkspaceDirs,
  useWorkspaceFileSearch,
  useWorkspaces,
} from "./composerHooks";
export * from "./composerTypes";
export { isHighRiskConfirm, RELAYED_ALLOW_OPTION_ID, resolveCardConfirmAnswers, resolveConfirmActions } from "./confirmActions";
export type { DbActions, SaveDbInput } from "./databaseActions";
export type { DbExportActions, ExportDone, ExportFailureKind, ExportRun } from "./databaseExportActions";
export { classifyExportCode, classifyExportError, ExportFailure } from "./databaseExportActions";
export { useDbCall, useDbConnections, useDbDatabases, useDbSchemaChoices, useRetryCatalog } from "./databaseHooks";
export type { DbQueryActions, SessionRef, TableRef } from "./databaseQueryActions";
export { useTableDdl, useTableDescription } from "./databaseQueryHooks";
export * from "./databaseQueryTypes";
export type { DbRunActions, HistoryQuery, RunRequest } from "./databaseRunActions";
export { HISTORY_LIMIT } from "./databaseRunActions";
export { useCompletion, useHistory } from "./databaseRunHooks";
export * from "./databaseRunTypes";
export * from "./databaseTypes";
export { createFailureActions, type FailureActions, type RecoverTaskInput } from "./failureActions";
export { type UseFailureActionState, type UseUnknownTasksResult, useFailureActions, useUnknownTasks } from "./failureHooks";
export {
  type ClassifiedFailure,
  classifyHostError,
  deriveWindowFailureBanners,
  FailureActionError,
  type FailureActionKind,
  type FailureCode,
  type FailureTone,
  type PausedAccountVM,
  type TaskRecoveryDecision,
  type UnknownTaskVM,
  type WindowFailureBanner,
  type WindowFailureInput,
} from "./failureModel";
export { copiedPath, FILE_ACTION_LABELS, type FileAction, type FileActionContext, fileActions } from "./fileRefActions";
export {
  type FileRefParts,
  type FileRefTarget,
  fileRefKey,
  formatFileSize,
  type MentionSegment,
  mentionSegments,
  parseFileRef,
  parseLineSpec,
  SNIPPET_LINES,
  snippetRange,
} from "./fileRefs";
export { FileRefsContext, type FileRefsValue, useFileRefs } from "./fileRefsContext";
export { formatAge, formatCountdown, formatTimestamp, type TimestampFormat } from "./formatTimestamp";
export { type FrameData as HostFrameData, useFrameData, useWindowLayout, type WindowLayoutState } from "./frameHooks";
export {
  closedByRealError,
  deriveFrameSessions,
  type FrameSessionStatus,
  type FrameSessionVM,
  type FrameWorkspaceVM,
  newSessionBlock,
  sessionStatus,
} from "./frameModel";
export { HostDataProvider, useHostData, useOptionalHostData } from "./HostDataProvider";
export {
  type PendingInteractions,
  type UseTranscriptResult,
  useAnswerInteraction,
  usePendingInteractions,
  useTranscript,
  useTranscriptItemDetail,
} from "./hooks";
export { createHostData, createQueryClient, type HostData, type HostDataOptions } from "./hostData";
export {
  type InboxResourceError,
  type InboxResourceErrorKind,
  type SecretMetaVM,
  type SecretScopeKind,
  type SessionSummaryVM,
  secretsForScope,
  toInboxResourceError,
  useInboxSecrets,
  useInboxSessions,
  useInboxVaultStatus,
  useInvalidateInboxSecrets,
  type VaultStatusVM,
} from "./inboxResources";
export {
  type Consent,
  type DefinitionLocation,
  LangError,
  type LangFailure,
  type LanguageServerVM,
  languageName,
  serverForFile,
} from "./lang";
export { useLanguageServers } from "./langHooks";
export {
  forgetFileMissing,
  LocalFileError,
  type LocalFileFailure,
  type LocalFileKind,
  type LocalFileRange,
  type LocalFileVM,
  markFileMissing,
} from "./localFile";
export { actionNote, copyText, type LocalFileActionResult, type LocalFileShell, localFileShell } from "./localFileActions";
export { isReferenceMissing, type LocalFileRead, useFileMissing, useLang, useLocalFile, useRefreshLocalFile, useWorkspaceFiles } from "./localFileHooks";
export {
  LocalImageError,
  type LocalImageRefusal,
  type LocalImageState,
  localPathOf,
  shortPath,
} from "./localImage";
export { useLocalImage } from "./localImageHooks";
export {
  clearMcpAuthFlow,
  clearMcpAuthFlowsForSession,
  getMcpAuthFlow,
  type McpAuthFlow,
  setMcpAuthCallback,
  startMcpAuthFlow,
  useMcpAuthFlow,
} from "./mcpAuthStore";
export {
  describeMcpSummary,
  groupMcpServers,
  MCP_SECTION_ORDER,
  MCP_SECTION_TITLE,
  MCP_STATE_META,
  type McpGlyph,
  type McpGroups,
  type McpSection,
  type McpServerEntry,
  type McpState,
  type McpSummary,
  mcpStateOf,
  summarizeMcp,
} from "./mcpStatus";
export * from "./memberMode";
export type { MemoryActions, MemorySearchFilter } from "./memoryActions";
export { type MemoryRead, useMemoryCall, useMemoryEntries, useMemoryHistory, useMemorySearch, useUnverifiedMemoryCount } from "./memoryHooks";
export * from "./memoryModel";
export {
  classifyMemoryError,
  MEMORY_KINDS,
  type MemoryAuthorVM,
  type MemoryDraftVM,
  type MemoryEntryVM,
  MemoryFailure,
  type MemoryFailureKind,
  type MemoryFreshnessVM,
  type MemoryImportChoiceInput,
  type MemoryImportChoiceVM,
  type MemoryImportClassVM,
  type MemoryImportItemVM,
  type MemoryImportPreviewVM,
  type MemoryImportResultVM,
  type MemoryKindVM,
  type MemoryOperationVM,
  type MemoryRevisionVM,
  type MemorySearchResultVM,
  type MemoryValidityVM,
  memoryFailureText,
} from "./memoryTypes";
export { multiAgentCommand } from "./multiAgentCommand";
export {
  DEFAULT_PREFERENCES,
  normalizeThemeMode,
  normalizeUiScale,
  type PreferencesDocument,
  type PreferencesVM,
  resolveThemeMode,
  THEME_MODES,
  type ThemeModePref,
  UI_SCALES,
  uiScaleLabel,
} from "./preferencesModel";
export * from "./proposalModel";
export { queryKeys } from "./queryKeys";
export type { CursorStorage, ReadPositions } from "./readCursors";
export { type RelayedCardPreview, type RelayedPreview, relayedCardPreview, relayedInputPreview } from "./relayedPreview";
export { BLOCKED_HTTPS_URL_ERROR, isSafeHttpsUrl, openSafeHttpsUrl } from "./safeUrls";
export type { SaveSshInput, SshActions } from "./sshActions";
export { useSshCall, useSshConfigs, useSshImport } from "./sshHooks";
export * from "./sshModel";
export { hasHiddenCharacters, visibleText } from "./sshText";
export {
  classifySshError,
  type SshAuthVM,
  type SshConfigUserVM,
  type SshConfigVM,
  type SshDeleteVM,
  SshFailure,
  type SshHopVM,
  type SshImportCandidateVM,
  type SshImportIssueVM,
  type SshImportVM,
  type SshListVM,
  type SshSaveModeVM,
  type SshScopeVM,
  type SshStepName,
  type SshStepStatusVM,
  type SshStepVM,
  type SshTestResultVM,
  sshFailureText,
} from "./sshTypes";
export * from "./teamChannelModel";
export * from "./teamControlsModel";
export * from "./teamFollowUpModel";
export * from "./teamGraphModel";
export {
  type CallResult,
  type ReadCursorState,
  type RecoverInput,
  type RoleOption,
  rolesFromConfig,
  TEAM_DIFF_ID,
  type TeamCall,
  type TeamChannelRead,
  type TeamRead,
  useFollowUpTask,
  usePostChannelMessage,
  usePruneWorktrees,
  useReadCursor,
  useRecoverTask,
  useReopenSealedLines,
  useRestartTask,
  useRoleCatalog,
  useStopTask,
  useTeamChannel,
  useTeamDiff,
  useTeamList,
  useTeamView,
  useVendorModelLists,
  useVendorModelSets,
} from "./teamHooks";
export * from "./teamMetrics";
export * from "./teamTreeModel";
export * from "./teamTypes";
export * from "./teamUsageModel";
export { checkWorkspaceName, patchConfigName } from "./tomlName";
export { PAGE_LIMIT } from "./transcriptLoader";
export * from "./types";
export {
  asVaultFailure,
  classifyVaultError,
  type PutSecretInput,
  type StoredSecretVM,
  VaultFailure,
  type VaultFailureKind,
  type VaultPhase,
  type VaultStateVM,
} from "./vaultActions";
export { useDeleteSecret, usePutSecret, useStoredSecrets, useVaultLock, useVaultSetup, useVaultState, useVaultUnlock } from "./vaultHooks";
export { claimWindow, createWindowLayoutStore, LAYOUT_SAVE_DELAY_MS, MAX_SAVED_WINDOWS, type WindowLayoutStore, type WindowLocks } from "./windowLayout";
export { type WorkerLabel, workerLabel } from "./workerLabel";
export {
  type LinkInput,
  type RootInput,
  type StepInput,
  WORK_ITEMS_PAGE_LIMIT,
  type WorkItemLinkTargetKindName,
  type WorkItemListFilter,
  type WorkItemListResult,
  type WorkItemsActions,
} from "./workitemsActions";
export {
  useWorkItem,
  useWorkItemDetails,
  useWorkItems,
  useWorkItemsRefresh,
  useWorkItemWrite,
  type WorkItemRead,
  workItemFailureText,
} from "./workitemsHooks";
export {
  classifyWorkItemError,
  type PRReaderVM,
  type SessionPlanVM,
  type WorkItemCombinedCIVM,
  type WorkItemDetailVM,
  WorkItemFailure,
  type WorkItemFailureKind,
  type WorkItemKindVM,
  type WorkItemLinkSourceVM,
  type WorkItemLinkStateVM,
  type WorkItemLinkTargetKindVM,
  type WorkItemLinkVM,
  type WorkItemListViewVM,
  type WorkItemNoteVM,
  type WorkItemPRReaderStateVM,
  type WorkItemPullRequestVM,
  type WorkItemSnapshotSourceVM,
  type WorkItemSnapshotVM,
  type WorkItemStatusCategoryVM,
  type WorkItemStepVM,
  type WorkItemSummaryVM,
} from "./workitemsTypes";
export type {
  ConfigPatchInput,
  ConfigPatchValue,
  WorkspaceActions,
} from "./workspaceActions";
export {
  type EditableFile,
  type FileChange,
  type FileWatchEvent,
  type LineEnding,
  NO_TURN_BASELINE,
  type OpenFileRef,
  type SavedFile,
  type TurnBaseline,
  type WorkspaceFileEditor,
  WorkspaceFileError,
  type WorkspaceFileFailure,
} from "./workspaceFiles";
export { type DetailRead, useEffectiveConfig, usePreferences, useWorkspaceDetail, useWorkspaceRoots, type WorkspaceRootsRead } from "./workspaceHooks";
export { classifyWorkspaceError } from "./workspaceMappers";
export {
  type ConfigErrorVM,
  type ConfigIssueVM,
  type EffectiveConfigVM,
  type PolicyDiffVM,
  type PutRootInput,
  type RootAccess,
  type RootDetailVM,
  type UpdateRootInput,
  type WorkspaceDetailVM,
  WorkspaceFailure,
  type WorkspaceFailureKind,
} from "./workspaceTypes";

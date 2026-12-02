// The host data layer's public surface. Views import from here only.

export { classifyImageSrc, type ImageSrcKind, isPublicImageUrl } from "../../shared/remoteImage";
export type { SavedWindowVM } from "./appStateActions";
export type { DraftSendState } from "./composerHooks";
export {
  useDraftSend,
  useInterruptSession,
  useSendPrompt,
  useSetSessionMode,
  useVendorModels,
  useVendorProbes,
  useVendorSessions,
  useWorkspace,
  useWorkspaces,
} from "./composerHooks";
export * from "./composerTypes";
export { type FrameData as HostFrameData, useFrameData, useWindowLayout, type WindowLayoutState } from "./frameHooks";
export { deriveFrameSessions, type FrameSessionStatus, type FrameSessionVM, type FrameWorkspaceVM, sessionStatus } from "./frameModel";
export { HostDataProvider, useHostData } from "./HostDataProvider";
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
export type {
  ConfigPatchInput,
  ConfigPatchValue,
  WorkspaceActions,
} from "./workspaceActions";
export { type DetailRead, useEffectiveConfig, usePreferences, useWorkspaceDetail } from "./workspaceHooks";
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

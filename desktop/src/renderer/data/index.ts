// The host data layer's public surface. Views import from here only.

export { classifyImageSrc, type ImageSrcKind, isPublicImageUrl } from "../../shared/remoteImage";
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
export { PAGE_LIMIT } from "./transcriptLoader";
export * from "./types";

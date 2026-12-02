// The host data layer's public surface. Views import from here only.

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
  type SecretMetaVM,
  type SecretScopeKind,
  type SessionSummaryVM,
  secretsForScope,
  useInboxSecrets,
  useInboxSessions,
  useInboxVaultStatus,
  useInvalidateInboxSecrets,
  type VaultStatusVM,
} from "./inboxResources";
export { PAGE_LIMIT } from "./transcriptLoader";
export * from "./types";

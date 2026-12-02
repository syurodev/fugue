// Query keys for the unary reads. A page key carries the store generation, so
// a read started before a resync is never shared with one started after it.

export const queryKeys = {
  pendingInteractions: ["interactions", "pending"] as const,
  transcriptPage: (session: string, before: number, limit: number, generation: number) => ["transcript", "page", session, before, limit, generation] as const,
  transcriptDetail: (session: string, itemId: string, revision: number) => ["transcript", "detail", session, itemId, revision] as const,
};

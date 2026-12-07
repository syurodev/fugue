// Which cached reads a memory write makes stale. The host data layer wraps the
// memory actions with this, so the list, the searches, the history and the
// sidebar's unverified count re-read after every write, in whichever view it
// was made.

import type { QueryClient } from "@tanstack/react-query";
import type { MemoryActions } from "./memoryActions";
import { queryKeys } from "./queryKeys";

/**
 * The same actions, but every write marks the workspace's memory reads stale once it settles. A refused write
 * (a stale revision, a secret) does too: the host may hold something newer than the cache.
 */
export function withMemoryInvalidation(actions: MemoryActions, queryClient: QueryClient): MemoryActions {
  const settled = async <T>(workspaceId: string, call: Promise<T>): Promise<T> => {
    try {
      return await call;
    } finally {
      void queryClient.invalidateQueries({ queryKey: queryKeys.memoryWorkspace(workspaceId) });
    }
  };
  return {
    ...actions,
    add: (ws, draft) => settled(ws, actions.add(ws, draft)),
    update: (ws, entry, draft) => settled(ws, actions.update(ws, entry, draft)),
    invalidate: (ws, entry, reason) => settled(ws, actions.invalidate(ws, entry, reason)),
    verify: (ws, entry) => settled(ws, actions.verify(ws, entry)),
    restore: (ws, current, revision) => settled(ws, actions.restore(ws, current, revision)),
    applyImport: (ws, previewId, choices, importFile) => settled(ws, actions.applyImport(ws, previewId, choices, importFile)),
  };
}

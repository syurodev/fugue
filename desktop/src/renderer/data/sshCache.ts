// Which cached reads an SSH write makes stale. The host data layer wraps the SSH actions with this, so every list
// re-reads after a write in whichever view made it: the screen and every picker. A refused write does too, since
// the host may hold something newer than the cache. The write resolves only after the lists are fresh,
// so a view that selects the result never sees a list that lacks it.

import type { QueryClient } from "@tanstack/react-query";
import { queryKeys } from "./queryKeys";
import type { SshActions } from "./sshActions";

/** Marks every SSH read stale and resolves once the reads that are on screen have been fetched again. */
export function invalidateSsh(queryClient: QueryClient): Promise<void> {
  return queryClient.invalidateQueries({ queryKey: queryKeys.sshAll });
}

export function withSshInvalidation(actions: SshActions, queryClient: QueryClient): SshActions {
  const settled = async <T>(call: Promise<T>): Promise<T> => {
    try {
      return await call;
    } finally {
      // Waited for: the view selects the saved or the next configuration as soon as this resolves, and it must find it in the list it holds.
      await invalidateSsh(queryClient);
    }
  };
  return {
    ...actions,
    save: (input) => settled(actions.save(input)),
    remove: (id, ws, confirm) => settled(actions.remove(id, ws, confirm)),
    duplicate: (id, ws) => settled(actions.duplicate(id, ws)),
    // A trusted key changes the configuration the list shows.
    trustHostKey: (id, ws, fingerprint) => settled(actions.trustHostKey(id, ws, fingerprint)),
  };
}

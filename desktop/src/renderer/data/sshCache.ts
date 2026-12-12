// Which cached reads an SSH write makes stale. The host data layer wraps the SSH actions with this, so every list
// re-reads after a write in whichever view made it: the screen and every picker. A refused write does too, since
// the host may hold something newer than the cache.

import type { QueryClient } from "@tanstack/react-query";
import { queryKeys } from "./queryKeys";
import type { SshActions } from "./sshActions";

export function invalidateSsh(queryClient: QueryClient): void {
  void queryClient.invalidateQueries({ queryKey: queryKeys.sshAll });
}

export function withSshInvalidation(actions: SshActions, queryClient: QueryClient): SshActions {
  const settled = async <T>(call: Promise<T>): Promise<T> => {
    try {
      return await call;
    } finally {
      invalidateSsh(queryClient);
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

// Which cached reads an API client write makes stale: all of them, the tree and the environments. The write resolves only after
// the reads on screen are fresh, so a view that selects what it just made finds it in the list it holds. A refused write marks
// them stale too, since the files may hold something newer than the cache.

import type { QueryClient } from "@tanstack/react-query";
import type { ApiClientActions } from "./apiClientActions";
import { queryKeys } from "./queryKeys";

export function invalidateApiClient(queryClient: QueryClient): Promise<void> {
  return queryClient.invalidateQueries({ queryKey: queryKeys.apiAll });
}

export function withApiClientInvalidation(actions: ApiClientActions, queryClient: QueryClient): ApiClientActions {
  const settled = async <T>(call: Promise<T>): Promise<T> => {
    try {
      return await call;
    } finally {
      await invalidateApiClient(queryClient);
    }
  };
  return {
    ...actions,
    createRequest: (...args) => settled(actions.createRequest(...args)),
    rename: (...args) => settled(actions.rename(...args)),
    duplicate: (...args) => settled(actions.duplicate(...args)),
    move: (...args) => settled(actions.move(...args)),
    remove: (...args) => settled(actions.remove(...args)),
    saveEnvironment: (...args) => settled(actions.saveEnvironment(...args)),
    deleteEnvironment: (...args) => settled(actions.deleteEnvironment(...args)),
    setActiveEnvironment: (...args) => settled(actions.setActiveEnvironment(...args)),
    saveRequestDoc: (...args) => settled(actions.saveRequestDoc(...args)),
  };
}

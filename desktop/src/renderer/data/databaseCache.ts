// Which cached reads a database write makes stale (FUG-291). The host data layer wraps the actions with this, so the connection list and the
// nodes of the connection that changed re-read after a write in whichever view made it. A refused write does too, since the host may hold
// something newer than the cache. The write resolves only after those reads are fresh. Another connection's tree is left alone.

import type { QueryClient } from "@tanstack/react-query";
import type { DbActions } from "./databaseActions";
import { queryKeys } from "./queryKeys";

/** Every database read: a vault change withholds or returns the details of every connection. */
export function invalidateDatabase(queryClient: QueryClient): Promise<void> {
  return queryClient.invalidateQueries({ queryKey: queryKeys.databaseAll });
}

/** The connection list, and what the connection `id` shows: its tree, its databases and its schema list. */
function invalidateConnection(queryClient: QueryClient, id: string, withList: boolean): Promise<unknown> {
  return Promise.all([
    withList ? queryClient.invalidateQueries({ queryKey: queryKeys.databaseConnectionsAll }) : undefined,
    id === "" ? undefined : queryClient.invalidateQueries({ queryKey: queryKeys.databaseCatalogOf(id) }),
    id === "" ? undefined : queryClient.invalidateQueries({ queryKey: queryKeys.databaseDatabases(id) }),
    id === "" ? undefined : queryClient.invalidateQueries({ queryKey: queryKeys.databaseSchemaTabOf(id) }),
  ]);
}

export function withDatabaseInvalidation(actions: DbActions, queryClient: QueryClient): DbActions {
  const settled = async <T>(call: Promise<T>, id: () => string, withList: boolean): Promise<T> => {
    try {
      return await call;
    } finally {
      await invalidateConnection(queryClient, id(), withList);
    }
  };
  return {
    ...actions,
    save: (input) => {
      let id = input.connection.id;
      return settled(
        actions.save(input).then((saved) => {
          id = saved.id;
          return saved;
        }),
        () => id,
        true,
      );
    },
    remove: (id, ws) => settled(actions.remove(id, ws), () => id, true),
    // The copy is new: only the list changes.
    duplicate: (id, ws) => settled(actions.duplicate(id, ws), () => "", true),
    // A refresh drops the host's cache: that connection's nodes read again.
    refreshSchema: (id, ws, database, schema) => settled(actions.refreshSchema(id, ws, database, schema), () => id, false),
    // A provided password lets a node that failed for want of it load.
    providePassword: (id, ws, secrets) => settled(actions.providePassword(id, ws, secrets), () => id, false),
  };
}

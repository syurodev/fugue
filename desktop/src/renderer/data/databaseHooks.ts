// Hooks for the Database sidebar and form (FUG-291). The host has no Database topic, so reads happen when a view mounts
// and again after every write (databaseCache) and every vault change. Writes are not TanStack mutations on purpose: a mutation
// keeps its variables in the mutation cache, and Save carries a password. `useDbCall` keeps a pending flag and nothing else.

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useRef, useState } from "react";
import type { DbActions } from "./databaseActions";
import { classifyDbError, DbFailure, type DbListVM } from "./databaseTypes";
import { useHostData } from "./HostDataProvider";
import { queryKeys } from "./queryKeys";

export interface DbListRead {
  readonly data: DbListVM | undefined;
  readonly isLoading: boolean;
  readonly error: DbFailure | null;
  readonly refetch: () => void;
}

/** The global connections and the workspace's own. */
export function useDbConnections(workspaceId: string): DbListRead {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.databaseConnections(workspaceId),
    queryFn: () => data.database.list(workspaceId),
    staleTime: 5_000,
    refetchOnMount: "always",
    retry: false,
  });
  return { data: q.data, isLoading: q.isPending, error: q.error ? classifyDbError(q.error) : null, refetch: () => void q.refetch() };
}

/** The databases a saved connection's user can connect to: the General tab's dropdown. Read only when `enabled`. */
export function useDbDatabases(id: string, workspaceId: string, enabled: boolean) {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.databaseDatabases(id),
    queryFn: () => data.database.listDatabases(id, workspaceId),
    enabled: enabled && id !== "",
    staleTime: 30_000,
    retry: false,
  });
  return {
    databases: q.data ?? [],
    isLoading: q.isFetching,
    error: q.error ? classifyDbError(q.error) : null,
    refetch: () => void q.refetch(),
  };
}

/**
 * Every schema of a saved connection, ignoring its schema filter, for the Schemas tab: a schema the filter hides must stay on offer so
 * it can be ticked again. `database` is what the caller's engine reads the catalog of ("" for an engine that lists schemas directly);
 * this layer knows no engine.
 */
export function useDbSchemaChoices(id: string, workspaceId: string, database: string, enabled: boolean) {
  const { database: actions } = useHostData();
  return useQuery({
    queryKey: queryKeys.databaseSchemaTab(id, database),
    queryFn: async () => (await actions.listSchemas(id, workspaceId, database, true)).schemas,
    enabled: enabled && id !== "",
    staleTime: 15_000,
    retry: false,
  });
}

export interface DbCall<A, R> {
  /** Runs the call; a second call while one is pending is refused. Rejects with a `DbFailure`. */
  readonly run: (arg: A) => Promise<R>;
  readonly isPending: boolean;
}

/** One call with a pending flag and a guard against a second one; its argument and result are not stored. */
export function useDbCall<A, R>(call: (actions: DbActions, arg: A) => Promise<R>): DbCall<A, R> {
  const data = useHostData();
  const [isPending, setPending] = useState(false);
  const inFlight = useRef(false);
  const run = useCallback(
    async (arg: A): Promise<R> => {
      if (inFlight.current) throw new DbFailure("busy");
      inFlight.current = true;
      setPending(true);
      try {
        return await call(data.database, arg);
      } catch (error) {
        throw classifyDbError(error);
      } finally {
        inFlight.current = false;
        setPending(false);
      }
    },
    [call, data],
  );
  return { run, isPending };
}

/** Reads one connection's open tree nodes again (a failed node offers Retry). */
export function useRetryCatalog(): (connectionId: string) => void {
  const queryClient = useQueryClient();
  return useCallback((connectionId: string) => void queryClient.invalidateQueries({ queryKey: queryKeys.databaseCatalogOf(connectionId) }), [queryClient]);
}

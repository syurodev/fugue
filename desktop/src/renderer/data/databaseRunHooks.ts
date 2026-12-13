// Reads of a SQL file's editor (FUG-293): the names it completes and the history panel. Both go through the query cache; a schema refresh or a
// database write (databaseCache) makes the completion stale.

import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { type CompletionVM, NO_COMPLETION } from "./databaseRunTypes";
import { classifyDbError } from "./databaseTypes";
import { useHostData } from "./HostDataProvider";
import { queryKeys } from "./queryKeys";

/** The tables and columns of `schemas` ("" entries dropped; none: every schema the connection shows). Empty until it has loaded, and on a failure: typing never waits on it. */
export function useCompletion(connectionId: string, workspaceId: string, schemas: readonly string[]): CompletionVM {
  const data = useHostData();
  const wanted = schemas.filter((s) => s !== "");
  const q = useQuery({
    queryKey: queryKeys.databaseCompletion(connectionId, wanted.join("\u0000")),
    queryFn: () => data.databaseRun.completion(connectionId, workspaceId, wanted),
    enabled: connectionId !== "",
    staleTime: 60_000,
    retry: false,
  });
  return q.data ?? NO_COMPLETION;
}

export function useHistory(connectionId: string, workspaceId: string, search: string, revision: number) {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.databaseHistory(connectionId, search, revision),
    queryFn: () => data.databaseRun.history({ connectionId, workspaceId, search }),
    enabled: connectionId !== "",
    staleTime: 0,
    retry: false,
    placeholderData: keepPreviousData,
  });
  return { entries: q.data ?? [], loading: q.isFetching, error: q.error ? classifyDbError(q.error) : null, reload: () => void q.refetch() };
}

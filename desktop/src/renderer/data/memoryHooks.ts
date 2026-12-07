// React Query hooks for workspace memory. The host has no memory topic yet, so
// the reads poll gently while a view holds them. Writes go through the data
// layer's actions, which mark the workspace's reads stale (memoryCache.ts).

import { keepPreviousData, useMutation, useQuery } from "@tanstack/react-query";
import { useHostData } from "./HostDataProvider";
import type { MemoryActions } from "./memoryActions";
import { type MemoryFilters, searchFilterOf } from "./memoryModel";
import { classifyMemoryError, type MemoryEntryVM, type MemoryFailure, type MemoryRevisionVM, type MemorySearchResultVM } from "./memoryTypes";
import { queryKeys } from "./queryKeys";

/** How often an open Memory view and the sidebar count read again: agents write while the user looks. */
const MEMORY_POLL_MS = 15_000;

export interface MemoryRead<T> {
  readonly data: T | undefined;
  readonly isLoading: boolean;
  readonly error: MemoryFailure | null;
  readonly refetch: () => void;
}

const asFailure = (error: unknown): MemoryFailure | null => (error === null || error === undefined ? null : classifyMemoryError(error));

/** Every entry of a workspace, invalid and superseded included; the view filters. */
export function useMemoryEntries(workspaceId: string): MemoryRead<readonly MemoryEntryVM[]> {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.memoryEntries(workspaceId),
    queryFn: () => data.memory.list(workspaceId),
    enabled: workspaceId !== "",
    staleTime: 5_000,
    refetchInterval: MEMORY_POLL_MS,
    placeholderData: keepPreviousData,
  });
  return { data: q.data, isLoading: q.isPending && workspaceId !== "", error: asFailure(q.error), refetch: () => void q.refetch() };
}

/** The host's ranked hits for a query; idle (no data) while the query is blank. */
export function useMemorySearch(workspaceId: string, query: string, filters: MemoryFilters): MemoryRead<MemorySearchResultVM> {
  const data = useHostData();
  const trimmed = query.trim();
  const filter = searchFilterOf(filters);
  const q = useQuery({
    queryKey: queryKeys.memorySearch(workspaceId, trimmed, JSON.stringify(filter)),
    queryFn: () => data.memory.search(workspaceId, trimmed, filter),
    enabled: workspaceId !== "" && trimmed !== "",
    staleTime: 5_000,
    placeholderData: keepPreviousData,
  });
  return { data: trimmed === "" ? undefined : q.data, isLoading: q.isFetching && trimmed !== "", error: asFailure(q.error), refetch: () => void q.refetch() };
}

/** The sidebar's number: valid entries nobody verified yet. Undefined until the first read, and on any failure (a badge never shows an error). */
export function useUnverifiedMemoryCount(workspaceId: string): number | undefined {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.memoryUnverified(workspaceId),
    queryFn: async () => (await data.memory.listUnverified(workspaceId)).length,
    enabled: workspaceId !== "",
    staleTime: 5_000,
    refetchInterval: MEMORY_POLL_MS,
  });
  return q.data;
}

/** The revisions of one entry, newest first; read only while the history is open. */
export function useMemoryHistory(workspaceId: string, entryId: string, enabled: boolean): MemoryRead<readonly MemoryRevisionVM[]> {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.memoryHistory(workspaceId, entryId),
    queryFn: async () => (await data.memory.history(workspaceId, entryId)).toSorted((a, b) => b.revision - a.revision),
    enabled: enabled && workspaceId !== "" && entryId !== "",
    staleTime: 0,
  });
  return { data: q.data, isLoading: q.isPending && enabled, error: asFailure(q.error), refetch: () => void q.refetch() };
}

/** A memory call with its pending flag. The data layer marks the workspace's reads stale when a write settles (memoryCache.ts). */
export function useMemoryCall<A, R>(
  run: (actions: MemoryActions, args: A) => Promise<R>,
): {
  readonly write: (args: A) => Promise<R>;
  readonly isPending: boolean;
} {
  const data = useHostData();
  const mutation = useMutation({ mutationFn: (args: A) => run(data.memory, args) });
  return { write: (args) => mutation.mutateAsync(args), isPending: mutation.isPending };
}

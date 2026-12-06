// React Query hooks for the task hub. The list keeps its previous page while a
// refetch or a filter change runs (no blank flash, task-hub §8.3), and any
// workitems topic event marks every read stale.

import { keepPreviousData, useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useHostData } from "./HostDataProvider";
import { queryKeys } from "./queryKeys";
import type { WorkItemListFilter, WorkItemsActions } from "./workitemsActions";
import {
  classifyWorkItemError,
  type PRReaderVM,
  type WorkItemDetailVM,
  type WorkItemFailure,
  type WorkItemFailureKind,
  type WorkItemSummaryVM,
} from "./workitemsTypes";

export interface WorkItemRead<T> {
  readonly data: T | undefined;
  readonly isLoading: boolean;
  readonly error: WorkItemFailure | null;
  readonly refetch: () => void;
}

const asFailure = (error: unknown): WorkItemFailure | null => (error === null || error === undefined ? null : classifyWorkItemError(error));

/** The failure text a view shows; the host's message text is never used. */
export function workItemFailureText(error: WorkItemFailure | undefined | null): string | undefined {
  if (!error) return undefined;
  const TEXT: Readonly<Record<WorkItemFailureKind, string>> = {
    not_found: "This work item no longer exists.",
    revision_conflict: "The item changed while you were editing. Reload and try again.",
    invalid_key: "That key or URL is not a recognizable Jira work item.",
    root_not_in_workspace: "That repository is not part of the item's workspace.",
    jira_not_connected: "Connect Jira to read live data.",
    config_invalid: "The work items configuration is invalid.",
    vault_locked: "The vault is locked, so item content is hidden.",
    unavailable: "The host is unreachable.",
    failed: "The work item call failed.",
  };
  return TEXT[error.kind];
}

export interface WorkItemListRead extends WorkItemRead<readonly WorkItemSummaryVM[]> {
  readonly prReader: PRReaderVM;
}

/** One filtered page of work items (the host answers at most 200 per page). */
export function useWorkItems(filter: WorkItemListFilter): WorkItemListRead {
  const data = useHostData();
  const key = [...queryKeys.workitems, filter.workspaceId ?? "", filter.statusCategory ?? "", filter.view ?? "all"] as const;
  const q = useQuery({
    queryKey: key,
    queryFn: async () => {
      const first = await data.workitems.list(filter);
      if (!first.nextCursor) return first;
      // One extra page so grouping, counts and the sidebar views see everything;
      // the host stops listing items long before this locally.
      const second = await data.workitems.list(filter, first.nextCursor);
      return { ...second, items: [...first.items, ...second.items], nextCursor: second.nextCursor };
    },
    staleTime: 15_000,
    refetchOnMount: "always",
    placeholderData: keepPreviousData,
  });
  return {
    data: q.data?.items,
    isLoading: q.isPending,
    error: asFailure(q.error),
    refetch: () => void q.refetch(),
    prReader: q.data?.prReader ?? { state: "ok", hint: "" },
  };
}

/** The hydrated detail of every id; the per-row agent and checklist columns read this same cache. */
export function useWorkItemDetails(itemIds: readonly string[]): ReadonlyMap<string, WorkItemDetailVM> {
  const data = useHostData();
  const queries = useQueries({
    queries: itemIds.map((itemId) => ({
      queryKey: queryKeys.workitem(itemId),
      queryFn: async () => {
        const res = await data.workitems.get(itemId);
        return { item: res.item, prReader: res.prReader };
      },
      staleTime: 15_000,
    })),
  });
  const map = new Map<string, WorkItemDetailVM>();
  for (const q of queries) {
    if (q.data) map.set(q.data.item.itemId, q.data.item);
  }
  return map;
}

/** The full view of one work item; the detail pane and the row hydration share the cache. */
export function useWorkItem(itemId: string): WorkItemRead<WorkItemDetailVM> & { readonly prReader: PRReaderVM } {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.workitem(itemId),
    queryFn: async () => {
      const res = await data.workitems.get(itemId);
      return { item: res.item, prReader: res.prReader };
    },
    enabled: itemId !== "",
    staleTime: 15_000,
  });
  return {
    data: q.data?.item,
    isLoading: q.isPending && itemId !== "",
    error: asFailure(q.error),
    refetch: () => void q.refetch(),
    prReader: q.data?.prReader ?? { state: "ok", hint: "" },
  };
}

/** Asks the host to re-read Jira and GitHub for the items (fire-and-return, 60 s throttled). */
export function useWorkItemsRefresh(): { readonly refresh: (itemIds: readonly string[]) => void } {
  const data = useHostData();
  return { refresh: (itemIds) => void data.workitems.refresh(itemIds).catch(() => undefined) };
}

/** A work item write that invalidates the family once it settles, so list and rows re-read. */
export function useWorkItemWrite<A, R>(
  run: (actions: WorkItemsActions, args: A) => Promise<R>,
): {
  readonly write: (args: A) => Promise<R>;
  readonly isPending: boolean;
  readonly error: WorkItemFailure | null;
} {
  const data = useHostData();
  const queryClient = useQueryClient();
  const mutation = useMutation({
    mutationFn: async (args: A) => {
      const result = await run(data.workitems, args);
      await queryClient.invalidateQueries({ queryKey: queryKeys.workitemsAll });
      return result;
    },
  });
  return { write: (args) => mutation.mutateAsync(args), isPending: mutation.isPending, error: asFailure(mutation.error) };
}

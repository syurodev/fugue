// Hooks for the workspace detail, its effective config and the app
// preferences (FUG-148). Writes are not hooks: the dialogs run their change
// chains against `useHostData().workspaces` and own their pending state, so a
// refetch caused by a topic event never resets a chain in flight.

import { useQueries, useQuery } from "@tanstack/react-query";
import { useHostData } from "./HostDataProvider";
import type { PreferencesVM } from "./preferencesModel";
import { queryKeys } from "./queryKeys";
import type { EffectiveConfigVM, RootDetailVM, WorkspaceDetailVM } from "./workspaceTypes";

export interface DetailRead<T> {
  readonly data: T | undefined;
  readonly isLoading: boolean;
  readonly error: Error | null;
  readonly refetch: () => Promise<unknown>;
}

/** One workspace with its raw config and hash; not read while `id` is empty or `enabled` is false. */
export function useWorkspaceDetail(id: string, enabled = true): DetailRead<WorkspaceDetailVM> {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.workspaceDetail(id),
    queryFn: () => data.workspaces.getDetail(id),
    enabled: id !== "" && enabled,
    staleTime: 0,
    refetchOnMount: "always",
  });
  return { data: q.data, isLoading: id !== "" && enabled && q.isPending, error: q.error, refetch: () => q.refetch() };
}

export function useEffectiveConfig(id: string): DetailRead<EffectiveConfigVM> {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.effectiveConfig(id),
    queryFn: () => data.workspaces.getEffectiveConfig(id),
    enabled: id !== "",
    staleTime: 0,
    refetchOnMount: "always",
  });
  return { data: q.data, isLoading: id !== "" && q.isPending, error: q.error, refetch: () => q.refetch() };
}

export function usePreferences(enabled = true): DetailRead<PreferencesVM> {
  const data = useHostData();
  const q = useQuery({ queryKey: queryKeys.preferences, queryFn: () => data.preferences.get(), enabled, staleTime: 5000, refetchOnMount: "always" });
  return { data: q.data, isLoading: q.isPending, error: q.error, refetch: () => q.refetch() };
}

/** The roots of several workspaces, each from the cached detail read (FUG-267: the Files tree shows every open workspace). */
export type WorkspaceRootsRead =
  | { readonly status: "loading" }
  | { readonly status: "failed" }
  | { readonly status: "ready"; readonly roots: readonly RootDetailVM[] };

export function useWorkspaceRoots(ids: readonly string[]): Readonly<Record<string, WorkspaceRootsRead>> {
  const data = useHostData();
  return useQueries({
    queries: ids.map((id) => ({
      queryKey: queryKeys.workspaceDetail(id),
      queryFn: () => data.workspaces.getDetail(id),
      staleTime: 30_000,
      retry: false,
    })),
    combine: (results) =>
      Object.fromEntries(
        results.map((q, i): [string, WorkspaceRootsRead] => [
          ids[i] ?? "",
          q.data ? { status: "ready", roots: q.data.roots } : q.isError ? { status: "failed" } : { status: "loading" },
        ]),
      ),
  });
}

// Hooks of the API client module (FUG-351). The collection and the environments are files, so they are read when a view mounts and
// again after every write (apiClientCache). Writes are not TanStack mutations: `useApiCall` keeps a pending flag and nothing else.

import { useQuery } from "@tanstack/react-query";
import { useCallback, useRef, useState } from "react";
import type { ApiClientActions } from "./apiClientActions";
import { type ApiCollectionVM, type ApiEnvironmentListVM, ApiFailure, classifyApiError } from "./apiClientTypes";
import { useHostData } from "./HostDataProvider";
import { queryKeys } from "./queryKeys";

export interface ApiRead<T> {
  readonly data: T | undefined;
  readonly isLoading: boolean;
  readonly error: ApiFailure | null;
  readonly refetch: () => void;
}

/** The folders and requests of a workspace root. `enabled` is false until the workspace and its root are known. */
export function useApiCollections(workspaceId: string, rootName: string): ApiRead<ApiCollectionVM> {
  const data = useHostData();
  const enabled = workspaceId !== "" && rootName !== "";
  const q = useQuery({
    queryKey: queryKeys.apiCollections(workspaceId, rootName),
    queryFn: () => data.apiClient.list(workspaceId, rootName),
    enabled,
    staleTime: 5_000,
    refetchOnMount: "always",
  });
  return { data: q.data, isLoading: enabled && q.isPending, error: q.error ? classifyApiError(q.error) : null, refetch: () => void q.refetch() };
}

export function useApiEnvironments(workspaceId: string, rootName: string): ApiRead<ApiEnvironmentListVM> {
  const data = useHostData();
  const enabled = workspaceId !== "" && rootName !== "";
  const q = useQuery({
    queryKey: queryKeys.apiEnvironments(workspaceId, rootName),
    queryFn: () => data.apiClient.listEnvironments(workspaceId, rootName),
    enabled,
    staleTime: 5_000,
    refetchOnMount: "always",
  });
  return { data: q.data, isLoading: enabled && q.isPending, error: q.error ? classifyApiError(q.error) : null, refetch: () => void q.refetch() };
}

/** The environment the workspace has chosen: its file name, "" for none. */
export function useActiveEnvironment(workspaceId: string): ApiRead<string> {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.apiActiveEnvironment(workspaceId),
    queryFn: () => data.apiClient.getActiveEnvironment(workspaceId),
    enabled: workspaceId !== "",
    staleTime: 5_000,
    refetchOnMount: "always",
  });
  return { data: q.data, isLoading: workspaceId !== "" && q.isPending, error: q.error ? classifyApiError(q.error) : null, refetch: () => void q.refetch() };
}

export interface ApiCall<A, R> {
  /** Runs the call; a second call while one is pending is refused. Rejects with an `ApiFailure`. */
  readonly run: (arg: A) => Promise<R>;
  readonly isPending: boolean;
}

export function useApiCall<A, R>(call: (actions: ApiClientActions, arg: A) => Promise<R>): ApiCall<A, R> {
  const data = useHostData();
  const [isPending, setPending] = useState(false);
  const inFlight = useRef(false);
  const run = useCallback(
    async (arg: A): Promise<R> => {
      if (inFlight.current) throw new ApiFailure("busy");
      inFlight.current = true;
      setPending(true);
      try {
        return await call(data.apiClient, arg);
      } catch (error) {
        throw classifyApiError(error);
      } finally {
        inFlight.current = false;
        setPending(false);
      }
    },
    [call, data],
  );
  return { run, isPending };
}

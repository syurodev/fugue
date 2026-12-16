// Hooks of the API client module (FUG-351). The collection and the environments are files, so they are read when a view mounts and
// again after every write (apiClientCache). Writes are not TanStack mutations: `useApiCall` keeps a pending flag and nothing else.

import { useQuery } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ApiClientActions } from "./apiClientActions";
import { type ApiCollectionVM, type ApiEnvironmentListVM, ApiFailure, type ApiRequestSummaryVM, classifyApiError } from "./apiClientTypes";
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

/** How many request files are read at once while a search needs their URLs. */
export const URL_FETCH_CONCURRENCY = 6;

export interface ApiRequestUrls {
  /** The URL text of every request read so far, by path. */
  readonly urls: ReadonlyMap<string, string>;
  /** True while requests the search needs are still being read. */
  readonly pending: boolean;
}

/**
 * The stored URL of each request, read with GetRequest because the listing carries none. Nothing is read until `enabled` (a search is
 * typed); each file is read once per version stamp and kept in the query cache, which the write invalidation of the `["api"]` keys
 * also marks stale. A file that cannot be read is skipped, not retried, so the name matches still show.
 */
export function useApiRequestUrls(workspaceId: string, rootName: string, requests: readonly ApiRequestSummaryVM[], enabled: boolean): ApiRequestUrls {
  const data = useHostData();
  const { queryClient } = data;
  const known = useRef(new Map<string, string>());
  const [snapshot, setSnapshot] = useState<ReadonlyMap<string, string>>(new Map());
  const [pending, setPending] = useState(false);

  useEffect(() => {
    if (!enabled || workspaceId === "" || rootName === "") return;
    const idOf = (r: ApiRequestSummaryVM) => `${workspaceId}\u0000${rootName}\u0000${r.path}\u0000${r.version}`;
    let absorbed = false;
    const missing: ApiRequestSummaryVM[] = [];
    for (const r of requests) {
      if (known.current.has(idOf(r))) continue;
      const cached = queryClient.getQueryData<string>(queryKeys.apiRequestUrl(workspaceId, rootName, r.path, r.version));
      if (cached === undefined) {
        missing.push(r);
      } else {
        known.current.set(idOf(r), cached);
        absorbed = true;
      }
    }
    if (absorbed) setSnapshot(new Map(known.current));
    if (missing.length === 0) return;
    let cancelled = false;
    let next = 0;
    setPending(true);
    const worker = async () => {
      for (let r = missing[next++]; r !== undefined && !cancelled; r = missing[next++]) {
        const path = r.path;
        try {
          const url = await queryClient.fetchQuery({
            queryKey: queryKeys.apiRequestUrl(workspaceId, rootName, path, r.version),
            queryFn: () => data.apiClient.getRequestUrl(workspaceId, rootName, path),
            staleTime: Number.POSITIVE_INFINITY,
            retry: false,
          });
          known.current.set(idOf(r), url);
          if (!cancelled) setSnapshot(new Map(known.current));
        } catch {
          // A request that cannot be read has no URL to match; its name still does.
        }
      }
    };
    void Promise.all(Array.from({ length: Math.min(URL_FETCH_CONCURRENCY, missing.length) }, worker)).then(() => {
      if (!cancelled) setPending(false);
    });
    return () => {
      cancelled = true;
      setPending(false);
    };
  }, [enabled, workspaceId, rootName, requests, queryClient, data]);

  const urls = useMemo(() => {
    const out = new Map<string, string>();
    if (!enabled) return out;
    for (const r of requests) {
      const url = snapshot.get(`${workspaceId}\u0000${rootName}\u0000${r.path}\u0000${r.version}`);
      if (url !== undefined) out.set(r.path, url);
    }
    return out;
  }, [enabled, requests, snapshot, workspaceId, rootName]);

  return { urls, pending: enabled && pending };
}

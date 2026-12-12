// The React side of the local file read (FUG-261): one file read as a cached query, and the missing-file cache a
// badge turns to plain text from.

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useSyncExternalStore } from "react";
import { fileRefKey } from "./fileRefs";
import { useOptionalHostData } from "./HostDataProvider";
import { forgetFileMissing, isFileMissing, LocalFileError, type LocalFileRange, type LocalFileVM, markFileMissing, subscribeFileMissing } from "./localFile";

export interface LocalFileRead {
  readonly data: LocalFileVM | undefined;
  readonly isLoading: boolean;
  /** Why it could not be read; undefined while loading or after a success. */
  readonly failure: "not_found" | "denied" | "failed" | undefined;
}

const HOVER_STALE_MS = 10_000;

/**
 * Reads a file (or a range of it) for a session's workspace and root. Nothing runs until `enabled`, so a badge
 * that has not been hovered costs no call. A "not found" answer marks the reference missing.
 */
export function useLocalFile(workspaceId: string, rootName: string, path: string, range: LocalFileRange | undefined, enabled: boolean): LocalFileRead {
  const localFiles = useOptionalHostData()?.localFiles;
  const active = enabled && localFiles !== undefined && workspaceId !== "" && path !== "";
  const key = fileRefKey(workspaceId, rootName, path);
  const q = useQuery({
    queryKey: ["local-file", workspaceId, rootName, path, range?.start ?? 0, range?.end ?? 0] as const,
    queryFn: () => (localFiles ? localFiles(workspaceId, rootName, path, range) : Promise.reject(new LocalFileError("failed"))),
    enabled: active,
    staleTime: HOVER_STALE_MS,
    retry: false,
  });
  const failure = q.error instanceof LocalFileError ? q.error.reason : q.error ? "failed" : undefined;
  useEffect(() => {
    if (failure === "not_found") markFileMissing(key);
    else if (q.data) forgetFileMissing(key);
  }, [failure, q.data, key]);
  return { data: q.data, isLoading: active && q.isPending, failure };
}

/** True while the reference is known to be missing; subscribes, so only a badge that was hovered uses it. */
export function useFileMissing(workspaceId: string, rootName: string, path: string): boolean {
  const key = fileRefKey(workspaceId, rootName, path);
  return useSyncExternalStore(
    subscribeFileMissing,
    () => isFileMissing(key),
    () => false,
  );
}

/** The one-time read an idle badge makes while drawing: no subscription, no call. */
export function isReferenceMissing(workspaceId: string, rootName: string, path: string): boolean {
  return isFileMissing(fileRefKey(workspaceId, rootName, path));
}

/** Reads one file's preview again: the host said it changed on disk. Matches the query of `useLocalFile` for that tab. */
export function useRefreshLocalFile(): (workspaceId: string, rootName: string, path: string) => void {
  const client = useQueryClient();
  return (workspaceId, rootName, path) => void client.invalidateQueries({ queryKey: ["local-file", workspaceId, rootName, path] });
}

/** The host side of the editor, or undefined in a page with no host (the editor is then not offered). */
export function useWorkspaceFiles() {
  return useOptionalHostData()?.workspaceFiles;
}

/** The language server side of the host (FUG-268), or undefined in a page with no host. */
export function useLang() {
  return useOptionalHostData()?.lang;
}

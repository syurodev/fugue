// The hooks the app frame reads: its workspaces and sessions, and this
// window's saved layout. The frame sees the host through these only.

import { useQuery } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo } from "react";
import { useVendorSessions, useWorkspaces } from "./composerHooks";
import { deriveFrameSessions, deriveFrameWorkspaces, type FrameSessionVM, type FrameWorkspaceVM } from "./frameModel";
import { useHostData } from "./HostDataProvider";
import { usePendingInteractions } from "./hooks";

export interface FrameData {
  readonly workspaces: readonly FrameWorkspaceVM[];
  /** Newest activity first. */
  readonly sessions: readonly FrameSessionVM[];
  /** The first read of workspaces or sessions has not finished. */
  readonly isLoading: boolean;
  readonly error: Error | null;
  readonly refetch: () => void;
}

/**
 * Workspaces and sessions for the sidebar. Sessions come from ListSessions and
 * are read again whenever the host's `vendor-sessions` topic reports a new
 * session or a state change; a session with a pending request shows as needing
 * approval (the same state the inbox reads).
 */
export function useFrameData(): FrameData {
  const workspaces = useWorkspaces();
  const sessions = useVendorSessions();
  const pending = usePendingInteractions();
  const derivedWorkspaces = useMemo(() => deriveFrameWorkspaces(workspaces.data ?? []), [workspaces.data]);
  const derivedSessions = useMemo(() => deriveFrameSessions(sessions.data ?? [], pending.items), [sessions.data, pending.items]);
  const { refetch: refetchWorkspaces } = workspaces;
  const { refetch: refetchSessions } = sessions;
  const refetch = useCallback(() => {
    refetchWorkspaces();
    refetchSessions();
  }, [refetchWorkspaces, refetchSessions]);
  return {
    workspaces: derivedWorkspaces,
    sessions: derivedSessions,
    isLoading: workspaces.isLoading || sessions.isLoading,
    error: workspaces.error ?? sessions.error,
    refetch,
  };
}

export interface WindowLayoutState {
  /** `loading` until the host answered; `unavailable` when it could not be read (the frame starts from its default). */
  readonly status: "loading" | "ready" | "unavailable";
  /** This window's saved layout document (JSON text), null when it has none. */
  readonly layout: string | null;
  /** Writes the layout after a pause. Nothing is written while the host is unavailable. */
  readonly save: (layout: string) => void;
}

/**
 * This window's saved layout. `enabled` is false until the host connection is
 * up; the read happens once. A saved layout is flushed when the page hides.
 */
export function useWindowLayout(enabled: boolean): WindowLayoutState {
  const data = useHostData();
  const query = useQuery({
    queryKey: ["appstate", "window"] as const,
    queryFn: () => data.windowLayout.load(),
    enabled,
    staleTime: Number.POSITIVE_INFINITY,
    gcTime: Number.POSITIVE_INFINITY,
  });
  useEffect(() => {
    const flush = () => void data.windowLayout.flush();
    window.addEventListener("pagehide", flush);
    return () => {
      window.removeEventListener("pagehide", flush);
      flush();
    };
  }, [data]);
  const save = useCallback((layout: string) => data.windowLayout.save(layout), [data]);
  const status = query.isSuccess ? "ready" : query.isError ? "unavailable" : "loading";
  // The read happens once, so the query keeps the layout this window started with; a frame that mounts again
  // (after the vault locked and unlocked) starts from the newest one this window saved.
  return { status, layout: data.windowLayout.held() ?? query.data?.layout ?? null, save };
}

// Hooks for the composer and the session list: vendors, models, workspaces,
// vendor sessions, and the draft session's send.

import { keepPreviousData, skipToken, type UseMutationResult, useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { DraftSender } from "./composerActions";
import type {
  BackgroundTaskResultVM,
  CancelQueuedResultVM,
  ContextUsageVM,
  DraftSendError,
  DraftStartInput,
  FileSearchVM,
  McpAuthResultVM,
  McpServerStatusVM,
  PromptAttachmentInput,
  SessionCommandsVM,
  VendorId,
  VendorModelsVM,
  VendorProbeVM,
  VendorSessionVM,
  WorkspaceDirEntryVM,
  WorkspaceSummaryVM,
  WorkspaceVM,
} from "./composerTypes";
import { type ContextSignals, contextRefreshReason, createRefreshCoalescer } from "./contextRefresh";
import { newSessionBlock } from "./frameModel";
import { useHostData } from "./HostDataProvider";
import { queryKeys } from "./queryKeys";

interface Read<T> {
  readonly data: T | undefined;
  readonly isLoading: boolean;
  readonly error: Error | null;
  readonly refetch: () => void;
}

const MODELS_POLL_MS = 2000;

/** Probes of every vendor: install, login and capabilities. Read once and kept; the draft opens it. */
export function useVendorProbes(): Read<readonly VendorProbeVM[]> {
  const data = useHostData();
  const q = useQuery({ queryKey: queryKeys.vendorProbes, queryFn: () => data.composer.probeVendors(), staleTime: 60_000 });
  return { data: q.data, isLoading: q.isPending, error: q.error, refetch: () => void q.refetch() };
}

/** The host's vendor sessions, newest information per session. */
export function useVendorSessions(): Read<readonly VendorSessionVM[]> {
  const data = useHostData();
  const q = useQuery({ queryKey: queryKeys.vendorSessions, queryFn: () => data.composer.listSessions(), staleTime: 5000, refetchOnMount: "always" });
  return { data: q.data, isLoading: q.isPending, error: q.error, refetch: () => void q.refetch() };
}

export function useWorkspaces(): Read<readonly WorkspaceSummaryVM[]> {
  const data = useHostData();
  const q = useQuery({ queryKey: queryKeys.workspaces, queryFn: () => data.composer.listWorkspaces(), staleTime: 30_000 });
  return { data: q.data, isLoading: q.isPending, error: q.error, refetch: () => void q.refetch() };
}

/** One workspace with its roots; disabled while `id` is empty. */
export function useWorkspace(id: string): Read<WorkspaceVM | undefined> {
  const data = useHostData();
  const q = useQuery({ queryKey: queryKeys.workspace(id), queryFn: () => data.composer.getWorkspace(id), enabled: id !== "", staleTime: 30_000 });
  return { data: q.data, isLoading: id !== "" && q.isPending, error: q.error, refetch: () => void q.refetch() };
}

/** Lists entries in one directory of a workspace root; disabled unless `enabled` and both ids are non-empty. */
export function useWorkspaceDir(workspaceId: string, rootName: string, path: string, enabled: boolean): Read<readonly WorkspaceDirEntryVM[]> {
  const data = useHostData();
  const active = enabled && workspaceId !== "" && rootName !== "";
  const q = useQuery({
    queryKey: queryKeys.workspaceDir(workspaceId, rootName, path),
    queryFn: () => data.composer.listWorkspaceDir(workspaceId, rootName, path),
    enabled: active,
    staleTime: 15_000,
  });
  return { data: q.data, isLoading: active && q.isPending, error: q.error, refetch: () => void q.refetch() };
}

/** One directory to list in the Files tree. */
export interface DirRef {
  readonly workspaceId: string;
  readonly rootName: string;
  readonly path: string;
}

/** What a tree needs of one directory: its entries once read, and whether the read is still running or failed. */
export interface DirRead {
  readonly entries: readonly WorkspaceDirEntryVM[] | undefined;
  readonly isLoading: boolean;
  readonly failed: boolean;
}

/** Lists several directories at once (the expanded ones of the Files tree), in the order asked; each is one cached read. */
export function useWorkspaceDirs(dirs: readonly DirRef[]): readonly DirRead[] {
  const data = useHostData();
  return useQueries({
    queries: dirs.map((dir) => ({
      queryKey: queryKeys.workspaceDir(dir.workspaceId, dir.rootName, dir.path),
      queryFn: () => data.composer.listWorkspaceDir(dir.workspaceId, dir.rootName, dir.path),
      staleTime: 15_000,
      retry: false,
    })),
    combine: (results) => results.map((q) => ({ entries: q.data, isLoading: q.isPending, failed: q.isError })),
  });
}

/** Marks every workspace read stale and reads the visible ones again: the Files tree's Refresh. */
export function useRefreshWorkspaceReads(): () => void {
  const client = useQueryClient();
  return useCallback(() => {
    void client.invalidateQueries({ queryKey: queryKeys.workspacesAll });
  }, [client]);
}

/** Quick open: the ranked files of a workspace for `query`. Keeps the last answer on screen while the next one loads. */
export function useWorkspaceFileSearch(workspaceId: string, query: string, enabled: boolean): Read<FileSearchVM | undefined> {
  const data = useHostData();
  const active = enabled && workspaceId !== "";
  const q = useQuery({
    queryKey: queryKeys.workspaceFiles(workspaceId, query),
    queryFn: () => data.composer.findWorkspaceFiles(workspaceId, query, FILE_SEARCH_LIMIT),
    enabled: active,
    staleTime: 2_000,
    placeholderData: keepPreviousData,
    retry: false,
  });
  return { data: q.data, isLoading: active && q.isPending, error: q.error, refetch: () => void q.refetch() };
}

/** The host answers at most this many results (the RPC's own cap). */
export const FILE_SEARCH_LIMIT = 200;

/**
 * Why a draft cannot start in the workspace of a sidebar row (no source folder), null when it can.
 * It shares the GetWorkspace read the draft composer makes, so opening the draft right after costs no second call.
 */
export function useNewSessionBlock(workspaceId: string): string | null {
  return newSessionBlock(useWorkspace(workspaceId).data);
}

/**
 * One vendor's model list. While `open` and the host answers `refreshing`,
 * it asks again every two seconds; closing the menu stops the polling.
 */
export function useVendorModels(vendor: VendorId, accountId: string, open: boolean): Read<VendorModelsVM> & { readonly refresh: () => void } {
  const data = useHostData();
  const client = useQueryClient();
  const key = queryKeys.vendorModels(vendor, accountId);
  const q = useQuery({
    queryKey: key,
    queryFn: () => data.composer.listVendorModels(vendor, accountId, false),
    staleTime: 60_000,
    refetchInterval: (query) => (open && query.state.data?.refreshing ? MODELS_POLL_MS : false),
  });
  return {
    data: q.data,
    isLoading: q.isPending,
    error: q.error,
    refetch: () => void q.refetch(),
    refresh: () => void client.fetchQuery({ queryKey: key, queryFn: () => data.composer.listVendorModels(vendor, accountId, true), staleTime: 0 }),
  };
}

/** Where a session's command list came from: draft panes look it up by this triple. */
export interface CommandOrigin {
  readonly vendor: VendorId | undefined;
  readonly workspaceId: string;
  readonly rootName: string;
}

/**
 * The command list of one running session. It is read on the first `/` and kept; a change of the session list marks it
 * stale, and it is read again only when `wanted` (the menu is asking) finds it stale. Every list read is also
 * remembered under its (vendor, workspace, root) for draft panes. Disabled while `sessionId` is empty.
 */
export function useSessionCommands(sessionId: string, origin: CommandOrigin, wanted: boolean): SessionCommandsVM | undefined {
  const data = useHostData();
  const client = useQueryClient();
  const { vendor, workspaceId, rootName } = origin;
  // The first read waits for the first `/`: an open session that never uses the menu never calls ListCommands.
  const [asked, setAsked] = useState(false);
  if (wanted && !asked) setAsked(true);
  const q = useQuery({
    queryKey: queryKeys.sessionCommands(sessionId),
    queryFn: sessionId === "" || !asked ? skipToken : () => data.composer.listCommands(sessionId),
    staleTime: Number.POSITIVE_INFINITY,
    refetchOnMount: false,
  });
  const list = q.data;
  useEffect(() => {
    if (list && vendor) client.setQueryData(queryKeys.seenCommands(vendor, workspaceId, rootName), list);
  }, [client, list, vendor, workspaceId, rootName]);
  const { isStale, isFetching, isError, refetch } = q;
  useEffect(() => {
    if (wanted && list !== undefined && isStale && !isFetching && !isError) void refetch();
  }, [wanted, list, isStale, isFetching, isError, refetch]);
  return list;
}

/** The last command list seen for a (vendor, workspace, root), or undefined. It makes no RPC. */
export function useSeenCommands(vendor: VendorId, workspaceId: string, rootName: string): SessionCommandsVM | undefined {
  return useQuery<SessionCommandsVM>({ queryKey: queryKeys.seenCommands(vendor, workspaceId, rootName), queryFn: skipToken }).data;
}

export interface DraftSendState {
  /** Starts the session and sends the prompt; resolves with the new session id. */
  readonly send: (input: DraftStartInput) => Promise<string>;
  readonly isSending: boolean;
  readonly error: DraftSendError | null;
  readonly reset: () => void;
}

/** The first send of one draft: StartSession, then Send. Each draft holds its own sender, so a double send starts one session. */
export function useDraftSend(): DraftSendState {
  const data = useHostData();
  const queryClient = useQueryClient();
  const sender: DraftSender = useMemo(() => data.composer.draftSender(), [data]);
  const [isSending, setSending] = useState(false);
  const [error, setError] = useState<DraftSendError | null>(null);
  const send = useCallback(
    async (input: DraftStartInput): Promise<string> => {
      // `busy` is set synchronously by the sender, so a second call in the same tick is refused.
      if (sender.busy) throw new Error("A send is already in progress");
      setSending(true);
      setError(null);
      try {
        const sessionId = await sender.send(input);
        void queryClient.invalidateQueries({ queryKey: queryKeys.vendorSessions });
        return sessionId;
      } catch (failure) {
        setError(failure as DraftSendError);
        throw failure;
      } finally {
        setSending(false);
      }
    },
    [sender, queryClient],
  );
  return { send, isSending, error, reset: () => setError(null) };
}

export type SendPromptInput = string | { readonly text: string; readonly attachments?: readonly PromptAttachmentInput[] };

/** Sends a prompt into a running session. */
export function useSendPrompt(sessionId: string): UseMutationResult<void, Error, SendPromptInput> {
  const data = useHostData();
  return useMutation({
    mutationFn: (input: SendPromptInput) =>
      typeof input === "string" ? data.composer.send(sessionId, input) : data.composer.send(sessionId, input.text, input.attachments),
  });
}

/** Steers a running turn with follow-up input. */
export function useSteerSession(sessionId: string): UseMutationResult<void, Error, SendPromptInput> {
  const data = useHostData();
  return useMutation({
    mutationFn: (input: SendPromptInput) =>
      typeof input === "string" ? data.composer.steer(sessionId, input) : data.composer.steer(sessionId, input.text, input.attachments),
  });
}

export function useInterruptSession(sessionId: string): UseMutationResult<void, Error, void> {
  const data = useHostData();
  return useMutation({ mutationFn: () => data.composer.interrupt(sessionId) });
}

export function useSetSessionMode(sessionId: string): UseMutationResult<void, Error, string> {
  const data = useHostData();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (mode: string) => data.composer.setSessionMode(sessionId, mode),
    onSettled: () => void queryClient.invalidateQueries({ queryKey: queryKeys.vendorSessions }),
  });
}

export function useSetSessionModel(sessionId: string): UseMutationResult<void, Error, string> {
  const data = useHostData();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (model: string) => data.composer.setSessionModel(sessionId, model),
    onSettled: () => void queryClient.invalidateQueries({ queryKey: queryKeys.vendorSessions }),
  });
}

export function useContextUsage(sessionId: string, enabled: boolean): Read<ContextUsageVM> {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.contextUsage(sessionId),
    queryFn: () => data.composer.getContextUsage(sessionId),
    enabled: sessionId !== "" && enabled,
    staleTime: 10_000,
  });
  return { data: q.data, isLoading: enabled && q.isPending, error: q.error, refetch: () => void q.refetch() };
}

/**
 * Reads the context usage again when a turn of the session ends, after a compaction and after a model switch.
 * Events only: no timer and no read per streamed token. Bursts share one request in flight. The popover's own
 * Refresh stays the manual path.
 */
export function useContextUsageAutoRefresh(sessionId: string, enabled: boolean, signals: ContextSignals): void {
  const queryClient = useQueryClient();
  const previous = useRef<ContextSignals | undefined>(undefined);
  const request = useMemo(
    () => createRefreshCoalescer(() => queryClient.refetchQueries({ queryKey: queryKeys.contextUsage(sessionId), type: "active" }, { cancelRefetch: false })),
    [queryClient, sessionId],
  );
  const { state, model, compactions } = signals;
  useEffect(() => {
    const next = { state, model, compactions };
    const reason = enabled ? contextRefreshReason(previous.current, next) : undefined;
    previous.current = next;
    if (reason) request();
  }, [enabled, state, model, compactions, request]);
}

export function useSessionMcpStatus(sessionId: string, enabled: boolean): Read<readonly McpServerStatusVM[]> {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.sessionMcpStatus(sessionId),
    queryFn: () => data.composer.getSessionMcpStatus(sessionId),
    enabled: sessionId !== "" && enabled,
    staleTime: 10_000,
  });
  return { data: q.data, isLoading: enabled && q.isPending, error: q.error, refetch: () => void q.refetch() };
}

export function useReconnectSessionMcp(sessionId: string): UseMutationResult<void, Error, string> {
  const data = useHostData();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (name: string) => data.composer.reconnectSessionMcp(sessionId, name),
    onSettled: () => void queryClient.invalidateQueries({ queryKey: queryKeys.sessionMcpStatus(sessionId) }),
  });
}

export function useToggleSessionMcp(sessionId: string): UseMutationResult<void, Error, { readonly name: string; readonly enabled: boolean }> {
  const data = useHostData();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({ name, enabled }) => data.composer.toggleSessionMcp(sessionId, name, enabled),
    onSettled: () => void queryClient.invalidateQueries({ queryKey: queryKeys.sessionMcpStatus(sessionId) }),
  });
}

export function useAuthenticateSessionMcp(sessionId: string): UseMutationResult<McpAuthResultVM, Error, string> {
  const data = useHostData();
  return useMutation({
    mutationFn: (name: string) => data.composer.authenticateSessionMcp(sessionId, name),
  });
}

export function useSubmitSessionMcpOAuthCallback(sessionId: string): UseMutationResult<void, Error, { readonly name: string; readonly callbackUrl: string }> {
  const data = useHostData();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({ name, callbackUrl }) => data.composer.submitSessionMcpOAuthCallback(sessionId, name, callbackUrl),
    onSettled: () => void queryClient.invalidateQueries({ queryKey: queryKeys.sessionMcpStatus(sessionId) }),
  });
}

export function useStopSessionTask(sessionId: string): UseMutationResult<void, Error, string> {
  const data = useHostData();
  return useMutation({
    mutationFn: (taskId: string) => data.composer.stopSessionTask(sessionId, taskId),
  });
}

export function useBackgroundSessionTask(sessionId: string): UseMutationResult<BackgroundTaskResultVM, Error, string> {
  const data = useHostData();
  return useMutation({
    mutationFn: (toolUseId: string) => data.composer.backgroundSessionTask(sessionId, toolUseId),
  });
}

export function useCancelSessionQueued(sessionId: string): UseMutationResult<CancelQueuedResultVM, Error, void> {
  const data = useHostData();
  return useMutation({
    mutationFn: () => data.composer.cancelSessionQueued(sessionId),
  });
}

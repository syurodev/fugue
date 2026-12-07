import { useSyncExternalStore } from "react";
import type { McpAuthResultVM } from "./composerTypes";

/** An OAuth sign-in in progress for one MCP server: the URL the user opens and the callback they pasted. */
export interface McpAuthFlow {
  readonly result: McpAuthResultVM;
  readonly callbackUrl: string;
}

// Kept outside the popover so dismissing it (an outside click to switch to the browser) never drops the
// pasted callback. Entries leave only on success or an explicit Cancel.
const flows = new Map<string, McpAuthFlow>();
const listeners = new Set<() => void>();

const keyOf = (sessionId: string, server: string): string => `${sessionId}\u0000${server}`;

function emit(): void {
  for (const l of listeners) l();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function getMcpAuthFlow(sessionId: string, server: string): McpAuthFlow | undefined {
  return flows.get(keyOf(sessionId, server));
}

export function startMcpAuthFlow(sessionId: string, server: string, result: McpAuthResultVM): void {
  flows.set(keyOf(sessionId, server), { result, callbackUrl: "" });
  emit();
}

export function setMcpAuthCallback(sessionId: string, server: string, callbackUrl: string): void {
  const key = keyOf(sessionId, server);
  const current = flows.get(key);
  if (!current) return;
  flows.set(key, { ...current, callbackUrl });
  emit();
}

export function clearMcpAuthFlow(sessionId: string, server: string): void {
  if (flows.delete(keyOf(sessionId, server))) emit();
}

/** Drops every flow of a session that has ended, so the store does not keep its URLs and pasted callbacks. */
export function clearMcpAuthFlowsForSession(sessionId: string): void {
  const prefix = `${sessionId}\u0000`;
  let removed = false;
  for (const key of [...flows.keys()]) {
    if (key.startsWith(prefix)) removed = flows.delete(key) || removed;
  }
  if (removed) emit();
}

/** Test seam: forget every flow. */
export function resetMcpAuthFlows(): void {
  flows.clear();
  emit();
}

export function useMcpAuthFlow(sessionId: string, server: string | null): McpAuthFlow | undefined {
  return useSyncExternalStore(subscribe, () => (server === null ? undefined : getMcpAuthFlow(sessionId, server)));
}

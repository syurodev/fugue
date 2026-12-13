// Which window handles a request an agent sent to a workspace (agent-ui UIA-17, UIA-E12, FUG-303). The host fans the
// event out to every window of the workspace, so the windows settle it here: only the window that was focused most
// recently may handle a request, and only one window may take any one request id. Pure: the clock is injected.

export const CLAIM_TTL_MS = 30_000;
export const CLAIM_MEMORY = 256;
export const CLAIM_ID_MAX_BYTES = 128;

export interface AgentUiFocus {
  /** A window was created: it is the newest, so it starts at the top. */
  opened(windowId: number): void;
  /** A window took the focus: it is now the most recent. */
  focused(windowId: number): void;
  closed(windowId: number): void;
  /** True for the most recently focused window, and for the first claim of that request id only. */
  claim(windowId: number, requestId: string): boolean;
}

export function createAgentUiFocus(now: () => number): AgentUiFocus {
  /** Most recent first. */
  let order: number[] = [];
  const claimed = new Map<string, number>();
  const top = (windowId: number) => {
    order = [windowId, ...order.filter((id) => id !== windowId)];
  };
  const prune = () => {
    const t = now();
    for (const [id, at] of claimed) {
      if (t - at >= CLAIM_TTL_MS) claimed.delete(id);
      else break;
    }
    while (claimed.size >= CLAIM_MEMORY) {
      const oldest = claimed.keys().next().value;
      if (oldest === undefined) break;
      claimed.delete(oldest);
    }
  };
  return {
    opened: top,
    focused: top,
    closed(windowId) {
      order = order.filter((id) => id !== windowId);
    },
    claim(windowId, requestId) {
      if (requestId === "" || new TextEncoder().encode(requestId).byteLength > CLAIM_ID_MAX_BYTES) return false;
      prune();
      if (order[0] !== windowId || claimed.has(requestId)) return false;
      claimed.set(requestId, now());
      return true;
    },
  };
}

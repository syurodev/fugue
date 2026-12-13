// What the agent asked the screens of this window to show (FUG-303). One entry per screen: a newer request for the
// same screen replaces the older one, so banners never pile up (agent-ui §7). The store only holds requests; the
// slot that shows a screen decides what to do with one, and nothing here calls the host.

import { createStore, type StoreApi } from "zustand/vanilla";
import type { AgentRequest, AgentScreenDef } from "./agentUiModel";

export interface AgentUiEntry {
  readonly request: AgentRequest;
  readonly def: AgentScreenDef;
  /** Counts the requests this window received; the order they came in. */
  readonly seq: number;
  /** The slot has taken the request (applied it or asked the user about it); a slot that mounts later skips a handled one. */
  readonly handled: boolean;
  /** The banner is on screen until the user dismisses it. */
  readonly bannerOpen: boolean;
}

export interface AgentUiState {
  readonly seq: number;
  readonly entries: Readonly<Record<string, AgentUiEntry>>;
  /** The newest request, which the frame opens a slot for. */
  readonly latest: AgentUiEntry | null;
  /** Saved items an agent session opened itself: `<screen>\u0000<item>` to the session id (agent-ui UIA-15). */
  readonly openedItems: Readonly<Record<string, string>>;
}

export interface AgentUiStoreActions {
  received(request: AgentRequest, def: AgentScreenDef): void;
  /** The slot dealt with the request: a remount must not apply it again. */
  handled(screen: string, requestId: string): void;
  dismissBanner(screen: string, requestId: string): void;
  rememberOpened(screen: string, itemId: string, sessionId: string): void;
  reset(): void;
}

export type AgentUiStore = StoreApi<AgentUiState & AgentUiStoreActions>;

export const openedKey = (screen: string, itemId: string): string => `${screen}\u0000${itemId}`;

const EMPTY: AgentUiState = { seq: 0, entries: {}, latest: null, openedItems: {} };

export function createAgentUiStore(): AgentUiStore {
  return createStore<AgentUiState & AgentUiStoreActions>()((set) => ({
    ...EMPTY,
    received(request, def) {
      set((s) => {
        const entry: AgentUiEntry = { request, def, seq: s.seq + 1, handled: false, bannerOpen: true };
        return { seq: entry.seq, entries: { ...s.entries, [request.screen]: entry }, latest: entry };
      });
    },
    handled(screen, requestId) {
      set((s) => {
        const entry = s.entries[screen];
        if (!entry || entry.request.requestId !== requestId || entry.handled) return s;
        const next = { ...entry, handled: true };
        return { entries: { ...s.entries, [screen]: next }, latest: s.latest?.seq === entry.seq ? next : s.latest };
      });
    },
    dismissBanner(screen, requestId) {
      set((s) => {
        const entry = s.entries[screen];
        if (!entry || entry.request.requestId !== requestId || !entry.bannerOpen) return s;
        return { entries: { ...s.entries, [screen]: { ...entry, bannerOpen: false } } };
      });
    },
    rememberOpened(screen, itemId, sessionId) {
      set((s) => ({ openedItems: { ...s.openedItems, [openedKey(screen, itemId)]: sessionId } }));
    },
    reset() {
      set(EMPTY);
    },
  }));
}

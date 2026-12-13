// The views' side of the agent-driven screens (FUG-303): the request a screen holds, the newest request the frame
// opens a slot for, and the watch on the `ui:<workspace_id>` topics of this window's workspaces.

import { useEffect, useMemo } from "react";
import { useStore } from "zustand";
import type { AgentUiEntry } from "./agentUiStore";
import { useHostData } from "./HostDataProvider";

/** The newest agent request for a screen, or undefined when none came. */
export function useAgentUiEntry(screen: string): AgentUiEntry | undefined {
  const { store } = useHostData().agentUi;
  return useStore(store, (s) => s.entries[screen]);
}

/** The newest request of any screen, for the frame to open a slot for. */
export function useAgentUiLatest(): AgentUiEntry | null {
  const { store } = useHostData().agentUi;
  return useStore(store, (s) => s.latest);
}

/** What the views do with a request: mark it dealt with, dismiss its banner, mute its session, remember an opened item. */
export function useAgentUiControls() {
  const { store, calls, now } = useHostData().agentUi;
  return useMemo(
    () => ({
      handled: (screen: string, requestId: string) => store.getState().handled(screen, requestId),
      dismissBanner: (screen: string, requestId: string) => store.getState().dismissBanner(screen, requestId),
      rememberOpened: (screen: string, itemId: string, sessionId: string) => store.getState().rememberOpened(screen, itemId, sessionId),
      openedBy: (screen: string, itemId: string): string | undefined => store.getState().openedItems[`${screen}\u0000${itemId}`],
      mute: (sessionId: string, screen: string) => calls.mute(sessionId, screen),
      /** The newest request for the screen, read now: a slot decides on this, never on a copy a render held. */
      current: (screen: string) => store.getState().entries[screen],
      now,
    }),
    [store, calls, now],
  );
}

/** Listens to the ui topic of each workspace while mounted. Only the app window may; the host refuses every other client. */
export function useAgentUiWatch(workspaceIds: readonly string[]): void {
  const { watch } = useHostData().agentUi;
  const key = workspaceIds.join("\u0000");
  useEffect(() => {
    const releases = (key === "" ? [] : key.split("\u0000")).map((id) => watch(id));
    return () => {
      for (const release of releases) release();
    };
  }, [watch, key]);
}

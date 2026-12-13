// The Secrets screen's side of an agent request (agent-ui §3.3, FUG-303). The screen is open only: it has no field to
// fill, so the request only shows the banner. A request that ran out before the slot could show it is dropped.

import { useEffect } from "react";
import { type AgentUiEntry, useAgentUiControls, useAgentUiEntry } from "../../data";

export const VAULT_SCREEN = "secrets.list";

/** The newest request for this workspace's Secrets screen, marked handled once the slot has it. */
export function useVaultAgentEntry(workspaceId: string): AgentUiEntry | undefined {
  const newest = useAgentUiEntry(VAULT_SCREEN);
  // Another workspace's request belongs to that workspace's slot.
  const entry = newest && newest.request.workspaceId === workspaceId ? newest : undefined;
  const controls = useAgentUiControls();
  useEffect(() => {
    const live = entry && controls.current(VAULT_SCREEN);
    if (!live || live.handled || live.request.requestId !== entry?.request.requestId) return;
    controls.handled(VAULT_SCREEN, live.request.requestId);
    if (live.request.expiresAtMs <= controls.now()) controls.dismissBanner(VAULT_SCREEN, live.request.requestId);
  }, [entry, controls]);
  return entry;
}

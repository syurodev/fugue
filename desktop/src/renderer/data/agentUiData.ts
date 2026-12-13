// Joins the receiver, the store and the `ui:<workspace_id>` subscriptions of one window (FUG-303).

import type { Client } from "@connectrpc/connect";
import type { UiActionsService } from "../../gen/fugue/uiactions/v1/uiactions_pb";
import type { HostConnectionManager } from "../rpc/hostConnection";
import { type AgentUiCalls, createAgentUiActions } from "./agentUiActions";
import { AGENT_SCREENS, createAgentReceiver } from "./agentUiModel";
import { type AgentUiStore, createAgentUiStore } from "./agentUiStore";
import { uiTopic } from "./topicRouter";

export interface AgentUiData {
  readonly store: AgentUiStore;
  readonly calls: AgentUiCalls;
  /** The clock requests are judged by: injected, so a test never waits. */
  readonly now: () => number;
  /** Listens to `ui:<workspace_id>` while at least one view holds the watch. The last release stops listening. */
  watch(workspaceId: string): () => void;
  /** The router's hook: filters and delivers one request. Nothing is logged. */
  accept(workspaceId: string, payload: Uint8Array): void;
}

/** The main process's answer, through the preload bridge. With no bridge (a browser, a test) nothing is claimed: fail closed. */
export function bridgeClaim(): (requestId: string) => Promise<boolean> {
  return (requestId) => {
    const bridge = typeof window === "undefined" ? undefined : window.fugue?.agentUi;
    return bridge ? bridge.claim(requestId) : Promise.resolve(false);
  };
}

export function createAgentUiData(
  manager: HostConnectionManager,
  client: Client<typeof UiActionsService>,
  claim: (requestId: string) => Promise<boolean> = bridgeClaim(),
  now: () => number = Date.now,
): AgentUiData {
  const store = createAgentUiStore();
  const receiver = createAgentReceiver({ now, claim, screens: AGENT_SCREENS, deliver: (request, def) => store.getState().received(request, def) });
  const held = new Map<string, number>();
  return {
    store,
    now,
    calls: createAgentUiActions(client),
    accept: (workspaceId, payload) => void receiver.accept(workspaceId, payload),
    watch(workspaceId) {
      const count = held.get(workspaceId) ?? 0;
      held.set(workspaceId, count + 1);
      if (count === 0) manager.addTopic(uiTopic(workspaceId));
      let released = false;
      return () => {
        if (released) return;
        released = true;
        const left = (held.get(workspaceId) ?? 1) - 1;
        if (left > 0) {
          held.set(workspaceId, left);
          return;
        }
        held.delete(workspaceId);
        manager.removeTopic(uiTopic(workspaceId));
      };
    },
  };
}

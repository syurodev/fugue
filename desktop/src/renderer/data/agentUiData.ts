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
  /** Listens to `ui:<workspace_id>` while at least one view holds the watch. The last release stops listening. */
  watch(workspaceId: string): () => void;
  /** The router's hook: filters and delivers one request. Nothing is logged. */
  accept(workspaceId: string, payload: Uint8Array): void;
}

export function createAgentUiData(manager: HostConnectionManager, client: Client<typeof UiActionsService>, now: () => number = Date.now): AgentUiData {
  const store = createAgentUiStore();
  const receiver = createAgentReceiver({ now, screens: AGENT_SCREENS, deliver: (request, def) => store.getState().received(request, def) });
  const held = new Map<string, number>();
  return {
    store,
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

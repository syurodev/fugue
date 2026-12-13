// What the SSH screen does with a request from an agent (FUG-303): the shared agent-request hook, told which screen and which
// saved items it can open.

import { type AgentApplication, type AgentAsk, type AgentRequestParams, type AgentRequestState, useAgentRequests } from "../../agentui";
import type { SshConfigVM } from "../../data";

export const SSH_SCREEN = "ssh.config";

export type SshAgentApplication = AgentApplication;
export type SshAgentAsk = AgentAsk;
export type SshAgentState = AgentRequestState;

export interface SshAgentParams extends Omit<AgentRequestParams, "screen" | "hasItem"> {
  readonly configs: readonly SshConfigVM[];
}

export function useSshAgentRequests({ configs, ...rest }: SshAgentParams): SshAgentState {
  return useAgentRequests({ ...rest, screen: SSH_SCREEN, hasItem: (id) => configs.some((c) => c.id === id) });
}

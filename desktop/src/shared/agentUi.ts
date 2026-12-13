// The one question the renderer asks the main process about agent requests (agent-ui UIA-17, FUG-303): may this window
// handle the request? The host sends a request to every window of the workspace, and the main process settles which one
// does. The answer is a boolean; the request itself never goes through here.

export const AGENT_UI_CLAIM_CHANNEL = "fugue:agent-ui-claim";

export interface AgentUiBridge {
  /** True when this window is the most recently focused one and nobody took the request id before. */
  claim(requestId: string): Promise<boolean>;
}

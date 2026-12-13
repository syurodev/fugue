import { describe, expect, it } from "vitest";
import type { AgentRequest } from "./agentUiModel";
import { AGENT_SCREENS } from "./agentUiModel";
import { createAgentUiStore, openedKey } from "./agentUiStore";

const def = AGENT_SCREENS[0];
if (!def) throw new Error("no screens");

const request = (id: string, patch: Partial<AgentRequest> = {}): AgentRequest => ({
  kind: "prefill",
  workspaceId: "ws-1",
  screen: "ssh.config",
  itemId: "",
  draft: {},
  sessionId: "s-1",
  sessionLabel: "Claude #1",
  requestId: id,
  expiresAtMs: 1,
  ...patch,
});

describe("agent ui store", () => {
  it("keeps one request per screen: a newer one replaces the older and opens its banner again", () => {
    const store = createAgentUiStore();
    store.getState().received(request("a"), def);
    store.getState().dismissBanner("ssh.config", "a");
    expect(store.getState().entries["ssh.config"]?.bannerOpen).toBe(false);
    store.getState().received(request("b"), def);
    const entry = store.getState().entries["ssh.config"];
    expect(entry?.request.requestId).toBe("b");
    expect(entry?.bannerOpen).toBe(true);
    expect(entry?.handled).toBe(false);
    expect(store.getState().latest?.seq).toBe(2);
  });

  it("ignores a dismissal or a handled mark for a request that is no longer the newest", () => {
    const store = createAgentUiStore();
    store.getState().received(request("a"), def);
    store.getState().received(request("b"), def);
    store.getState().dismissBanner("ssh.config", "a");
    store.getState().handled("ssh.config", "a");
    expect(store.getState().entries["ssh.config"]).toMatchObject({ bannerOpen: true, handled: false });
    store.getState().handled("ssh.config", "b");
    expect(store.getState().entries["ssh.config"]?.handled).toBe(true);
    expect(store.getState().latest?.handled).toBe(true);
  });

  it("remembers which session opened a saved item, and forgets everything on reset", () => {
    const store = createAgentUiStore();
    store.getState().rememberOpened("ssh.config", "cfg-1", "s-1");
    expect(store.getState().openedItems[openedKey("ssh.config", "cfg-1")]).toBe("s-1");
    store.getState().received(request("a"), def);
    store.getState().reset();
    expect(store.getState()).toMatchObject({ entries: {}, latest: null, openedItems: {}, seq: 0 });
  });
});

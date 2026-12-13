// @vitest-environment happy-dom
import { QueryClient } from "@tanstack/react-query";
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AGENT_SCREENS, type AgentRequest, createAgentUiStore, type HostData, HostDataProvider, type SshConfigVM } from "../../data";
import { type SshAgentParams, type SshAgentState, useSshAgentRequests } from "./useSshAgentRequests";

// The dirty-form question and the open rules, with the real request store and a fake mute call (UIA-E09, UIA-E16).

(globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const NOW = Date.UTC(2026, 11, 13, 9, 30);
const def = AGENT_SCREENS[0];
if (!def) throw new Error("no screens");

const config = (id: string): SshConfigVM => ({
  id,
  name: id,
  host: "h.example.internal",
  port: 22,
  user: "u",
  auth: "key_file",
  keyPath: "/k",
  saveMode: "forever",
  proxyJumpId: "",
  trustedHostKeys: [],
  scope: "global",
  workspaceId: "",
  hasSecret: true,
  updatedAtMs: 1,
});

const request = (patch: Partial<AgentRequest> = {}): AgentRequest => ({
  kind: "prefill",
  workspaceId: "ws-1",
  screen: "ssh.config",
  itemId: "",
  draft: { host: "agent.example.internal" },
  sessionId: "s-1",
  sessionLabel: "Claude #1",
  requestId: "req-1",
  expiresAtMs: NOW + 30_000,
  ...patch,
});

const base: SshAgentParams = {
  workspaceId: "ws-1",
  ready: true,
  configs: [config("cfg-1")],
  target: "new",
  currentId: undefined,
  unsaved: false,
  baseKey: "new-1",
  openItem: () => undefined,
  freshNew: () => "new-2",
};

function Probe({ params, out }: { readonly params: SshAgentParams; readonly out: { current: SshAgentState | undefined } }) {
  out.current = useSshAgentRequests(params);
  return null;
}

describe("SSH agent requests", () => {
  let root: Root;
  let host: HTMLElement;
  let store: ReturnType<typeof createAgentUiStore>;
  let mutes: { sessionId: string; screen: string }[];
  let clock = NOW;
  const out: { current: SshAgentState | undefined } = { current: undefined };
  const state = (): SshAgentState => {
    if (!out.current) throw new Error("the probe has not rendered");
    return out.current;
  };

  const mount = (params: Partial<SshAgentParams>) => {
    const data = {
      queryClient: new QueryClient(),
      start: () => () => undefined,
      agentUi: {
        store,
        calls: { mute: async (sessionId: string, screen: string) => void mutes.push({ sessionId, screen }) },
        watch: () => () => undefined,
        accept: () => undefined,
        now: () => clock,
      },
    } as unknown as HostData;
    act(() => root.render(createElement(HostDataProvider, { data }, createElement(Probe, { params: { ...base, ...params }, out }))));
  };
  const receive = (patch?: Partial<AgentRequest>) => act(() => store.getState().received(request(patch), def));

  beforeEach(() => {
    store = createAgentUiStore();
    mutes = [];
    clock = NOW;
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("applies a draft to a clean new form without asking, and marks the request handled", () => {
    mount({});
    receive();
    expect(state().ask).toBeNull();
    expect(state().application).toBeNull(); // the editor of the fresh form is `new-2`, not yet shown
    expect(store.getState().entries["ssh.config"]?.handled).toBe(true);
  });

  it("applies to the editor it opens: the application is for that editor's key", () => {
    mount({ freshNew: () => "new-1" });
    receive();
    expect(state().application?.target).toBe("new-1");
    expect(state().application?.request.requestId).toBe("req-1");
  });

  it("asks 'Replace with the agent's draft?' when the form has unsaved changes, and applies nothing until the user agrees", () => {
    mount({ unsaved: true, freshNew: () => "new-1" });
    receive();
    expect(state().ask).toMatchObject({ reason: "dirty", request: { requestId: "req-1" } });
    expect(state().application).toBeNull();
    act(() => state().replace());
    expect(state().ask).toBeNull();
    expect(state().application?.request.requestId).toBe("req-1");
    expect(mutes).toEqual([]);
  });

  it("drops the draft and mutes the session for the screen when the user keeps their form", async () => {
    mount({ unsaved: true });
    receive();
    await act(async () => state().keep());
    expect(state().ask).toBeNull();
    expect(state().application).toBeNull();
    expect(mutes).toEqual([{ sessionId: "s-1", screen: "ssh.config" }]);
  });

  it("asks about a saved item that this session did not open, even when it is clean", () => {
    mount({ target: "existing", currentId: "cfg-1", baseKey: "cfg-1" });
    receive();
    expect(state().ask).toMatchObject({ reason: "existing" });
    expect(state().application).toBeNull();
  });

  it("applies to a saved item this session opened itself with an open request", () => {
    const openItem = vi.fn();
    mount({ openItem });
    receive({ kind: "open", itemId: "cfg-1", draft: {}, requestId: "open-1" });
    expect(openItem).toHaveBeenCalledWith("cfg-1");
    mount({ target: "existing", currentId: "cfg-1", baseKey: "cfg-1", openItem });
    receive({ requestId: "req-2" });
    expect(state().ask).toBeNull();
    expect(state().application).toMatchObject({ target: "cfg-1", request: { requestId: "req-2" } });
  });

  it("still asks when another session sends the draft for an item the first session opened", () => {
    store.getState().rememberOpened("ssh.config", "cfg-1", "s-1");
    mount({ target: "existing", currentId: "cfg-1", baseKey: "cfg-1" });
    receive({ sessionId: "s-2" });
    expect(state().ask).not.toBeNull();
  });

  it("does not leave a form with unsaved changes to open an item", () => {
    const openItem = vi.fn();
    mount({ unsaved: true, openItem });
    receive({ kind: "open", itemId: "cfg-1", draft: {} });
    expect(openItem).not.toHaveBeenCalled();
  });

  it("ignores a request for another workspace's screen and waits until the list is read", () => {
    mount({ ready: false });
    receive();
    expect(store.getState().entries["ssh.config"]?.handled).toBe(false);
    mount({ ready: true, workspaceId: "ws-2" });
    expect(state().entry).toBeUndefined();
    expect(store.getState().entries["ssh.config"]?.handled).toBe(false);
  });

  it("ties the question to its form: ask on one saved item, move to another, and Replace changes nothing", () => {
    mount({ target: "existing", currentId: "cfg-1", baseKey: "cfg-1" });
    receive();
    const stale = state().replace;
    expect(state().ask).toMatchObject({ baseKey: "cfg-1", currentId: "cfg-1" });
    // The user moves to a dirty form of another item. The question is gone, and a stale Replace does nothing.
    mount({ target: "existing", currentId: "cfg-2", baseKey: "cfg-2", unsaved: true });
    expect(state().ask).toBeNull();
    act(() => stale());
    expect(state().application).toBeNull();
    expect(state().ask).toBeNull();
  });

  it("drops a request that expired before the slot could handle it: no question, no fill, banner closed", () => {
    clock = NOW + 31_000;
    mount({ freshNew: () => "new-1" });
    receive();
    expect(state().ask).toBeNull();
    expect(state().application).toBeNull();
    expect(store.getState().entries["ssh.config"]).toMatchObject({ handled: true, bannerOpen: false });
  });

  it("does not fill when the user dismissed the chip and opened the screen by hand later", () => {
    receive();
    // The chip's Dismiss marks the request handled before any slot exists.
    act(() => store.getState().handled("ssh.config", "req-1"));
    mount({ freshNew: () => "new-1" });
    expect(state().application).toBeNull();
    expect(state().ask).toBeNull();
  });

  it("does not fill on a late Open after the request ran out", () => {
    receive();
    clock = NOW + 30_001;
    mount({ freshNew: () => "new-1" });
    expect(state().application).toBeNull();
  });

  it("lets only one of two slots for the same screen apply a request", () => {
    const fresh = vi.fn(() => "new-1");
    receive();
    mount({ freshNew: fresh });
    const other = vi.fn(() => "new-9");
    // A second slot reads the store as it is now: the request is already handled.
    mount({ freshNew: other });
    expect(fresh).toHaveBeenCalledTimes(1);
    expect(other).not.toHaveBeenCalled();
  });

  it("two slots mounted together, one entry: the live re-check of the store stops the second apply", () => {
    const first = vi.fn(() => "new-1");
    const second = vi.fn(() => "new-2");
    const outs = [{ current: undefined }, { current: undefined }] as { current: SshAgentState | undefined }[];
    const data = {
      queryClient: new QueryClient(),
      start: () => () => undefined,
      agentUi: { store, calls: { mute: async () => undefined }, watch: () => () => undefined, accept: () => undefined, now: () => clock },
    } as unknown as HostData;
    const slot = (freshNew: () => string, o: { current: SshAgentState | undefined }) =>
      createElement(Probe, { key: freshNew.name + String(outs.indexOf(o)), params: { ...base, freshNew }, out: o });
    // Both effects run on the same unhandled entry in one commit: only the store read as it is now tells them apart.
    act(() => store.getState().received(request(), def));
    act(() => root.render(createElement(HostDataProvider, { data }, slot(first, outs[0] as never), slot(second, outs[1] as never))));
    expect(first.mock.calls.length + second.mock.calls.length).toBe(1);
  });
});

// @vitest-environment happy-dom
import { QueryClient } from "@tanstack/react-query";
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { type HostData, HostDataProvider, type SshActions, type SshConfigVM, type SshStepVM, type SshTestResultVM } from "../../data";
import { type SshTestControls, useSshTest } from "./useSshTest";

// The test hook against a fake SshActions: which configuration a trust or a secret is sent for, and how the stream ends.

(globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const config = (patch: Partial<SshConfigVM> = {}): SshConfigVM => ({
  id: "cfg-1",
  name: "Target",
  host: "inner.example.internal",
  port: 22,
  user: "deploy",
  auth: "password",
  keyPath: "",
  saveMode: "never",
  proxyJumpId: "jump-1",
  trustedHostKeys: [],
  scope: "global",
  workspaceId: "",
  hasSecret: false,
  updatedAtMs: 1,
  ...patch,
});

const failedAt = (patch: Partial<SshStepVM>): SshTestResultVM => ({
  ok: false,
  failed: { step: "host_key", hop: "target", status: "failed", errorCode: "", fingerprint: "", knownFingerprints: [], ...patch },
  warnings: [],
});

interface Call {
  readonly id: string;
  readonly signal: AbortSignal | undefined;
}

function fakeActions(results: SshTestResultVM[]) {
  const log = { tests: [] as Call[], trusts: [] as { id: string; fingerprint: string }[], provides: [] as { id: string; secret: string }[] };
  const actions = {
    test: async (id: string, _ws: string, _onStep: (s: SshStepVM) => void, signal?: AbortSignal) => {
      log.tests.push({ id, signal });
      return results.shift() ?? { ok: true, failed: null, warnings: [] };
    },
    trustHostKey: async (id: string, _ws: string, fingerprint: string) => {
      log.trusts.push({ id, fingerprint });
      return config();
    },
    provideSecret: async (id: string, _ws: string, secret: string) => {
      log.provides.push({ id, secret });
    },
  } as unknown as SshActions;
  return { actions, log };
}

let root: Root;
let controls: SshTestControls;

function Probe({ config: c, nonce = 0 }: { readonly config: SshConfigVM | undefined; readonly nonce?: number }) {
  controls = useSshTest(c, "ws-1", nonce);
  return null;
}

function mount(actions: SshActions, c: SshConfigVM | undefined) {
  const data = { ssh: actions, queryClient: new QueryClient(), start: () => () => undefined } as unknown as HostData;
  const render = (next: SshConfigVM | undefined, nonce = 0) =>
    act(async () => {
      root.render(createElement(HostDataProvider, { data }, createElement(Probe, { config: next, nonce })));
    });
  return { render, first: () => render(c) };
}

/** Lets pending promise callbacks run inside act. */
const flush = () => act(async () => undefined);

beforeEach(() => {
  root = createRoot(document.createElement("div"));
});

afterEach(async () => {
  await act(async () => root.unmount());
});

describe("useSshTest (FUG-287)", () => {
  it("trusts a jump host's key for the jump configuration, then tests again", async () => {
    const { actions, log } = fakeActions([failedAt({ hop: "jump", errorCode: "ssh.host_key_unknown", fingerprint: "SHA256:jump" })]);
    await mount(actions, config()).first();
    await act(async () => controls.run());
    await flush();
    expect(controls.state.outcome).toMatchObject({ kind: "host_key_unknown", hop: "jump" });
    await act(async () => controls.trust());
    await flush();
    expect(log.trusts).toEqual([{ id: "jump-1", fingerprint: "SHA256:jump" }]);
    expect(log.tests).toHaveLength(2);
    expect(controls.state.outcome?.kind).toBe("passed");
  });

  it("trusts the target's own key for the target", async () => {
    const { actions, log } = fakeActions([failedAt({ errorCode: "ssh.host_key_changed", fingerprint: "SHA256:new", knownFingerprints: ["SHA256:old"] })]);
    await mount(actions, config()).first();
    await act(async () => controls.run());
    await flush();
    await act(async () => controls.trust());
    await flush();
    expect(log.trusts).toEqual([{ id: "cfg-1", fingerprint: "SHA256:new" }]);
  });

  it("never trusts a revoked key", async () => {
    const { actions, log } = fakeActions([failedAt({ errorCode: "ssh.host_key_revoked", fingerprint: "SHA256:bad" })]);
    await mount(actions, config()).first();
    await act(async () => controls.run());
    await flush();
    await act(async () => controls.trust());
    await flush();
    expect(log.trusts).toEqual([]);
    expect(log.tests).toHaveLength(1);
  });

  it("hands each secret over by its own configuration's id, skips an empty one, and tests again", async () => {
    const { actions, log } = fakeActions([failedAt({ step: "auth", hop: "jump", errorCode: "ssh.password_required" })]);
    await mount(actions, config()).first();
    await act(async () => controls.run());
    await flush();
    await act(async () =>
      controls.provide([
        { configId: "jump-1", secret: "jump-secret" },
        { configId: "cfg-1", secret: "" },
        { configId: "cfg-1", secret: "target-secret" },
      ]),
    );
    await flush();
    expect(log.provides).toEqual([
      { id: "jump-1", secret: "jump-secret" },
      { id: "cfg-1", secret: "target-secret" },
    ]);
    expect(log.tests).toHaveLength(2);
  });

  it("ends the stream of the first test when Test again starts another, and on unmount", async () => {
    const { actions, log } = fakeActions([]);
    await mount(actions, config()).first();
    await act(async () => controls.run());
    await act(async () => controls.run());
    expect(log.tests[0]?.signal?.aborted).toBe(true);
    expect(log.tests[1]?.signal?.aborted).toBe(false);
    await act(async () => root.unmount());
    expect(log.tests[1]?.signal?.aborted).toBe(true);
    root = createRoot(document.createElement("div"));
  });

  it("starts over, and ends the stream, when the configuration changes", async () => {
    const { actions, log } = fakeActions([]);
    const view = mount(actions, config());
    await view.first();
    await act(async () => controls.run());
    await flush();
    expect(controls.state.phase).toBe("done");
    await view.render(config({ host: "other.example.internal", updatedAtMs: 2 }));
    expect(controls.state.phase).toBe("idle");
    expect(log.tests[0]?.signal?.aborted).toBe(true);
  });

  it("keeps the result when only a trusted key was added: the attempt after a trust must not be cut off", async () => {
    const { actions } = fakeActions([]);
    const view = mount(actions, config());
    await view.first();
    await act(async () => controls.run());
    await flush();
    await view.render(config({ trustedHostKeys: ["SHA256:new"], updatedAtMs: 2 }));
    expect(controls.state.phase).toBe("done");
  });

  it("starts over after a save that only replaced the secret: nothing the settings show changed, but the result is stale", async () => {
    const { actions } = fakeActions([]);
    const view = mount(actions, config({ hasSecret: true }));
    await view.first();
    await act(async () => controls.run());
    await flush();
    expect(controls.state.phase).toBe("done");
    // The same configuration as the list reads it back, hasSecret true before and after.
    await view.render(config({ hasSecret: true, updatedAtMs: 9 }), 0);
    expect(controls.state.phase).toBe("done");
    await view.render(config({ hasSecret: true, updatedAtMs: 9 }), 1);
    expect(controls.state.phase).toBe("idle");
  });

  it("does not test again once it is gone: a trust that settles late starts nothing", async () => {
    const { actions, log } = fakeActions([failedAt({ errorCode: "ssh.host_key_unknown", fingerprint: "SHA256:late" })]);
    let release: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const slow = {
      ...actions,
      trustHostKey: async (id: string, ws: string, fingerprint: string) => {
        await gate;
        return (actions as unknown as { trustHostKey: (a: string, b: string, c: string) => Promise<SshConfigVM> }).trustHostKey(id, ws, fingerprint);
      },
    } as unknown as SshActions;
    await mount(slow, config()).first();
    await act(async () => controls.run());
    await flush();
    await act(async () => controls.trust());
    await act(async () => root.unmount());
    release();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(log.tests).toHaveLength(1);
    root = createRoot(document.createElement("div"));
  });
});

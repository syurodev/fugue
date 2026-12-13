import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { MuteUISessionResponseSchema } from "../../gen/fugue/uiactions/v1/uiactions_pb";
import { until } from "../../testing/harness";
import { eventMessage, snapshotMessage, startDataLayer } from "./testing/dataHarness";
import { uiTopic } from "./topicRouter";

const encode = (value: unknown) => new TextEncoder().encode(JSON.stringify(value));
const request = (patch: Record<string, unknown> = {}) => ({
  kind: "prefill",
  screen: "ssh.config",
  draft: { host: "bastion.example.internal" },
  session_id: "s-1",
  session_label: "Claude #1",
  request_id: "req-1",
  expires_at: new Date(Date.now() + 30_000).toISOString(),
  ...patch,
});

describe("agent ui over the real data path (UIA-E10, UIA-E12)", () => {
  it("receives a request on the workspace's ui topic, and calls no host method for it (no save, test, trust or delete)", async () => {
    const calls: string[] = [];
    const record = (name: string) => () => {
      calls.push(name);
      throw new Error(`${name} must not be called`);
    };
    const layer = await startDataLayer(
      {
        ssh: {
          list: record("list"),
          get: record("get"),
          save: record("save"),
          delete: record("delete"),
          duplicate: record("duplicate"),
          importCandidates: record("importCandidates"),
          test: record("test"),
          trustHostKey: record("trustHostKey"),
          provideSecret: record("provideSecret"),
        },
        secrets: { putSecret: record("putSecret"), deleteSecret: record("deleteSecret") },
        uiactions: { muteUISession: record("muteUISession") },
      },
      (req) => (req.topic.startsWith("ui:") ? [snapshotMessage(1, "inc-A", new TextEncoder().encode("{}"))] : []),
    );
    await layer.connected();
    const release = layer.data.agentUi.watch("ws-1");
    await until(() => layer.feeds.requests.some((r) => r.topic === uiTopic("ws-1")));

    layer.feeds.push(uiTopic("ws-1"), eventMessage(2, "ui.request", encode(request())));
    await until(() => layer.data.agentUi.store.getState().entries["ssh.config"] !== undefined);
    expect(layer.data.agentUi.store.getState().entries["ssh.config"]?.request).toMatchObject({
      workspaceId: "ws-1",
      requestId: "req-1",
      sessionLabel: "Claude #1",
    });

    // A repeat, an expired request and an unknown screen change nothing.
    const seq = layer.data.agentUi.store.getState().seq;
    layer.feeds.push(uiTopic("ws-1"), eventMessage(3, "ui.request", encode(request())));
    layer.feeds.push(
      uiTopic("ws-1"),
      eventMessage(4, "ui.request", encode(request({ request_id: "r2", expires_at: new Date(Date.now() - 1000).toISOString() }))),
    );
    layer.feeds.push(uiTopic("ws-1"), eventMessage(5, "ui.request", encode(request({ request_id: "r3", screen: "terminal.session" }))));
    layer.feeds.push(uiTopic("ws-1"), eventMessage(6, "other", encode(request({ request_id: "r4" }))));
    layer.feeds.push(
      uiTopic("ws-1"),
      eventMessage(7, "ui.request", encode(request({ request_id: "r5", screen: "secrets.list", draft: undefined, kind: "open" }))),
    );
    await until(() => layer.data.agentUi.store.getState().entries["secrets.list"] !== undefined);
    expect(layer.data.agentUi.store.getState().seq).toBe(seq + 1);

    expect(calls).toEqual([]);
    release();
  });

  it("calls MuteUISession with the session and the screen, and nothing else", async () => {
    const muted: { sessionId: string; screen: string }[] = [];
    const layer = await startDataLayer({
      uiactions: {
        muteUISession: (req) => {
          muted.push({ sessionId: req.sessionId, screen: req.screen });
          return create(MuteUISessionResponseSchema, {});
        },
      },
    });
    await layer.connected();
    await layer.data.agentUi.calls.mute("s-1", "ssh.config");
    expect(muted).toEqual([{ sessionId: "s-1", screen: "ssh.config" }]);
  });

  it("stops listening when the last watch is released", async () => {
    const layer = await startDataLayer({}, () => []);
    await layer.connected();
    const a = layer.data.agentUi.watch("ws-2");
    const b = layer.data.agentUi.watch("ws-2");
    await until(() => layer.feeds.requests.filter((r) => r.topic === uiTopic("ws-2")).length === 1);
    a();
    a();
    b();
    await until(() => layer.host().cancelled > 0);
  });
});

describe("no path from an agent request to a write (UIA-10, UIA-T08)", () => {
  const rendererDir = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
  const dir = (...parts: string[]) => path.join(rendererDir, ...parts);
  const agentDir = fs
    .readdirSync(dir("agentui"))
    .filter((f) => /\.tsx?$/.test(f) && !f.includes(".test."))
    .map((f) => dir("agentui", f));
  const dataFiles = fs
    .readdirSync(dir("data"))
    .filter((f) => /^agentUi(?!.*\.test).*\.ts$/.test(f))
    .map((f) => dir("data", f));
  // The module and frame files that act on a request: none of them may reach a write.
  const handlers = [
    dir("modules", "ssh", "useSshAgentRequests.ts"),
    dir("modules", "ssh", "sshPrefill.ts"),
    dir("modules", "database", "dbPrefill.ts"),
    dir("modules", "database", "agentFill.tsx"),
    dir("modules", "vault", "useVaultAgentEntry.ts"),
    dir("frame", "useAgentOpen.tsx"),
  ];
  const files = [...agentDir, ...dataFiles, ...handlers];

  /** The module specifiers a file imports, and what it imports from them. */
  const importsOf = (source: string): { from: string; names: string }[] =>
    [...source.matchAll(/import\s+(?:type\s+)?([^;]*?)\s+from\s+["']([^"']+)["']/g)].map((m) => ({ names: m[1] ?? "", from: m[2] ?? "" }));

  it("the agent files never name a save, test, trust, delete or secret call (the mute call is the only host call)", () => {
    expect(files.length).toBeGreaterThan(14);
    for (const file of files) {
      const source = fs.readFileSync(file, "utf8");
      expect(source, file).not.toMatch(
        /\.(save|duplicate)\(|trustHostKey|provideSecret|putSecret|deleteSecret|testConnection|useSshCall|useSshTest|useDbCall|useDbTest|providePassword|SshConfigService|DatabaseService|SecretService|VaultService/,
      );
    }
  });

  it("none of them imports a write hook, an Actions module, or the generated ssh, secrets or vault clients", () => {
    for (const file of files) {
      for (const { from, names } of importsOf(fs.readFileSync(file, "utf8"))) {
        expect(`${file}: ${names}`, `${file} imports ${from}`).not.toMatch(
          /\buseSshCall\b|\buseSshTest\b|\buseDbCall\b|\buseDbTest\b|\buseVaultLock\b|\buseSecretWrites?\b|\bcreate(?!AgentUiActions\b)\w*Actions\b/,
        );
        // The mute call is the one Actions module an agent file may use, and only the data layer's own file does.
        if (/Actions$/.test(from) && !file.endsWith("agentUiData.ts")) expect(`${file} imports ${from}`).toBe("not an Actions module");
        expect(from, file).not.toMatch(/gen\/fugue\/(ssh|secrets|vault|database)\b/);
        expect(from, file).not.toMatch(/\/(ssh|vault|secrets|workspace|database|db)(Actions|Hooks)$/);
      }
    }
  });
});

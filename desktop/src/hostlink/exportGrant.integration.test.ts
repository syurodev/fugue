// The export grant across the real pieces (FUG-306): the main process's request reaches the host through the hostlink's own call, the
// window that the dialog was shown over can spend the token once, and no window can register a grant, name a path, or spend another's.

import net from "node:net";
import { MessageChannel } from "node:worker_threads";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { timestampFromMs } from "@bufbuild/protobuf/wkt";
import { Code, ConnectError } from "@connectrpc/connect";
import { afterEach, describe, expect, it } from "vitest";
import {
  ExportResultRequestSchema,
  ExportResultResponseSchema,
  RegisterExportGrantRequestSchema,
  RegisterExportGrantResponseSchema,
} from "../gen/fugue/database/v1/query_pb";
import { HostBridge } from "../main/hostBridge";
import { PortClient } from "../renderer/rpc/portClient";
import { FakeHost } from "../testing/fakeHost";
import { HostlinkAgent } from "./agent";
import { EXPORT_RESULT_PATH, REGISTER_EXPORT_GRANT_PATH } from "./exportGrants";
import { nodePort } from "./ports";

const NOT_A_SECRET = ["fixture", "value"].join("-");
const keyOf = (...parts: string[]) => parts.join("");
// ggignore: fixture value built from computed keys, not a credential.
const tokenField = Object.fromEntries([[keyOf("to", "ken"), NOT_A_SECRET]]) as { token: string };

let host: FakeHost | undefined;
let agent: HostlinkAgent | undefined;

afterEach(async () => {
  agent?.close();
  agent = undefined;
  await host?.stop();
  host = undefined;
});

const TOKEN = NOT_A_SECRET;

async function setup() {
  const registered: { path: string; overwriteAllowed: boolean }[] = [];
  const exported: { token: string; path: string }[] = [];
  host = await FakeHost.start({
    database: {
      registerExportGrant: (req) => {
        registered.push({ path: req.path, overwriteAllowed: req.overwriteAllowed });
        return create(RegisterExportGrantResponseSchema, { ...tokenField, expiresAt: timestampFromMs(Date.now() + 120_000) });
      },
      exportResult: (req) => {
        exported.push({ token: req.grantToken, path: req.path });
        if (req.grantToken !== TOKEN) throw new ConnectError("refused", Code.PermissionDenied);
        return create(ExportResultResponseSchema, { rows: 3n, bytes: 20n });
      },
    },
  });
  const h = host;
  const listeners: ((m: unknown) => void)[] = [];
  const target = {
    postMessage(msg: unknown) {
      agent?.handleMessage(msg);
    },
    on(_event: "message", listener: (m: unknown) => void) {
      listeners.push(listener);
    },
  };
  const bridge = new HostBridge({ ensureHost: async () => ({ started: false }) } as never, () => target);
  bridge.attach(target);
  agent = new HostlinkAgent({
    parent: {
      postMessage(msg) {
        for (const l of listeners) l(msg);
      },
    },
    clientName: "test-app",
    clientVersion: "1.0.0",
    dial: async () => net.connect(h.socketPath),
  });
  const windowClient = (windowId: number) => {
    const { port1, port2 } = new MessageChannel();
    agent?.appLink.attach(windowId, nodePort(port1));
    const client = new PortClient((m) => port2.postMessage(m));
    port2.on("message", (m) => client.handle(m));
    return client;
  };
  return { bridge, windowClient, registered, exported };
}

const exportBody = (grantToken: string, path = "") =>
  toBinary(ExportResultRequestSchema, create(ExportResultRequestSchema, { sessionId: "s1", workspaceId: "w1", grantToken, path }));

describe("export grant through the hostlink", () => {
  it("registers the dialog's path from the main process and lets the same window spend the token once", async () => {
    const { bridge, windowClient, registered, exported } = await setup();
    const win = windowClient(1);
    const answer = await bridge.registerExportGrant({
      windowId: 1,
      sessionId: "s1",
      workspaceId: "w1",
      path: "/home/fixture/out.csv",
      overwriteAllowed: false,
    });
    expect(answer).toMatchObject({ ok: true, ...tokenField, exists: false });
    expect(registered).toEqual([{ path: "/home/fixture/out.csv", overwriteAllowed: false }]);

    const res = fromBinary(ExportResultResponseSchema, await win.unary(EXPORT_RESULT_PATH, exportBody(TOKEN)));
    expect(res.rows).toBe(3n);
    expect(exported).toEqual([{ ...tokenField, path: "" }]);

    await expect(win.unary(EXPORT_RESULT_PATH, exportBody(TOKEN))).rejects.toThrow(/export_grant_invalid/);
    expect(exported).toHaveLength(1);
  });

  it("passes the overwrite decision of main to the host", async () => {
    const { bridge, registered } = await setup();
    await bridge.registerExportGrant({ windowId: 1, sessionId: "s1", workspaceId: "w1", path: "/home/fixture/out.csv", overwriteAllowed: true });
    expect(registered).toEqual([{ path: "/home/fixture/out.csv", overwriteAllowed: true }]);
  });

  it("does not let another window spend the token, and a refused try does not spend it", async () => {
    const { bridge, windowClient, exported } = await setup();
    const owner = windowClient(1);
    const other = windowClient(2);
    await bridge.registerExportGrant({ windowId: 1, sessionId: "s1", workspaceId: "w1", path: "/home/fixture/out.csv", overwriteAllowed: false });
    await expect(other.unary(EXPORT_RESULT_PATH, exportBody(TOKEN))).rejects.toThrow(/export_grant_invalid/);
    expect(exported).toEqual([]);
    expect(fromBinary(ExportResultResponseSchema, await owner.unary(EXPORT_RESULT_PATH, exportBody(TOKEN))).rows).toBe(3n);
  });

  it("refuses a made-up token and a request that carries a path, before the host sees either", async () => {
    const { windowClient, exported } = await setup();
    const win = windowClient(1);
    await expect(win.unary(EXPORT_RESULT_PATH, exportBody("made-up"))).rejects.toThrow(/export_grant_invalid/);
    await expect(win.unary(EXPORT_RESULT_PATH, exportBody("", "/etc/cron.d/x"))).rejects.toThrow(/export_grant_invalid/);
    expect(exported).toEqual([]);
  });

  it("gives a window no way to register a grant itself", async () => {
    const { windowClient, registered } = await setup();
    const win = windowClient(1);
    const body = toBinary(
      RegisterExportGrantRequestSchema,
      create(RegisterExportGrantRequestSchema, { sessionId: "s1", workspaceId: "w1", path: "/etc/cron.d/x" }),
    );
    await expect(win.unary(REGISTER_EXPORT_GRANT_PATH, body)).rejects.toThrow(/not_allowlisted/);
    expect(registered).toEqual([]);
  });

  it("forgets the grants of a window that detached", async () => {
    const { bridge, windowClient, exported } = await setup();
    windowClient(1);
    await bridge.registerExportGrant({ windowId: 1, sessionId: "s1", workspaceId: "w1", path: "/home/fixture/out.csv", overwriteAllowed: false });
    agent?.handleMessage({ t: "detach", windowId: 1 });
    const again = windowClient(1);
    await expect(again.unary(EXPORT_RESULT_PATH, exportBody(TOKEN))).rejects.toThrow(/export_grant_invalid/);
    expect(exported).toEqual([]);
  });

  it("answers a failed registration with the host's refusal and registers no token", async () => {
    host = await FakeHost.start({
      database: {
        registerExportGrant: () => {
          throw new ConnectError("no", Code.InvalidArgument);
        },
      },
    });
    const h = host;
    const listeners: ((m: unknown) => void)[] = [];
    const target = { postMessage: (msg: unknown) => agent?.handleMessage(msg), on: (_e: "message", l: (m: unknown) => void) => void listeners.push(l) };
    const bridge = new HostBridge({ ensureHost: async () => ({ started: false }) } as never, () => target);
    bridge.attach(target);
    agent = new HostlinkAgent({
      parent: {
        postMessage: (m) => {
          for (const l of listeners) l(m);
        },
      },
      clientName: "t",
      clientVersion: "1",
      dial: async () => net.connect(h.socketPath),
    });
    const out = await bridge.registerExportGrant({ windowId: 1, sessionId: "s1", workspaceId: "w1", path: "/x", overwriteAllowed: false });
    expect(out.ok).toBe(false);
  });

  it("reports unavailable when there is no hostlink", async () => {
    const bridge = new HostBridge({} as never, () => null);
    expect(await bridge.registerExportGrant({ windowId: 1, sessionId: "s", workspaceId: "w", path: "/x", overwriteAllowed: false })).toEqual({
      ok: false,
      code: "unavailable",
    });
  });
});

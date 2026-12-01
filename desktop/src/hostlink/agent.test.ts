// Tests for HostlinkAgent & HostBridge coordination: autostart ensure-host
// handshake, ES-05 fail-closed, app-background lease, drop-app-lease, and
// active-work queries for the close-last-window guard.

import net from "node:net";
import { MessageChannel } from "node:worker_threads";
import { create, fromBinary } from "@bufbuild/protobuf";
import { Code } from "@connectrpc/connect";
import { afterEach, describe, expect, it } from "vitest";
import { ClientKind } from "../gen/fugue/host/v1/hello_pb";
import { HostStatusResponseSchema } from "../gen/fugue/host/v1/status_pb";
import { TeamSummarySchema } from "../gen/fugue/tasks/v1/tasks_pb";
import { Vendor, VendorSessionSchema } from "../gen/fugue/vendors/v1/vendors_pb";
import { HostBridge } from "../main/hostBridge";
import { PortClient } from "../renderer/rpc/portClient";
import { FakeHost } from "../testing/fakeHost";
import { until } from "../testing/harness";
import { HostlinkAgent } from "./agent";
import { nodePort } from "./ports";
import { HostNotRunningError, UntrustedHostError } from "./socket";

let host: FakeHost | undefined;
let agent: HostlinkAgent | undefined;

afterEach(async () => {
  agent?.close();
  agent = undefined;
  await host?.stop();
  host = undefined;
});

describe("HostlinkAgent + HostBridge", () => {
  it("requests ensure-host from main on HostNotRunningError and connects once host-ready arrives", async () => {
    let hostStarted = false;
    let ensureCalls = 0;

    agent = new HostlinkAgent({
      parent: {
        postMessage(msg) {
          const m = msg as { t: string; requestId?: number };
          if (m.t === "ensure-host" && m.requestId !== undefined) {
            ensureCalls++;
            void FakeHost.start().then((started) => {
              host = started;
              hostStarted = true;
              agent?.handleMessage({ t: "host-ready", requestId: m.requestId });
            });
          }
        },
      },
      clientName: "test-app",
      clientVersion: "1.0.0",
      dial: async () => {
        if (!hostStarted || !host) throw new HostNotRunningError("missing");
        return net.connect(host.socketPath);
      },
    });

    const { port1, port2 } = new MessageChannel();
    agent.appLink.attach(1, nodePort(port1));
    const client = new PortClient((m) => port2.postMessage(m));
    port2.on("message", (m) => client.handle(m));

    const resBytes = await client.unary("/fugue.host.v1.HostService/HostStatus", new Uint8Array(0));
    expect(fromBinary(HostStatusResponseSchema, resBytes).hostVersion).toBe("test-1");
    expect(ensureCalls).toBe(1);
    expect(host?.hellos).toEqual([ClientKind.APP]);
  });

  it("never requests ensure-host when dial fails with UntrustedHostError (ES-05)", async () => {
    let ensureCalls = 0;
    agent = new HostlinkAgent({
      parent: {
        postMessage(msg) {
          if ((msg as { t: string }).t === "ensure-host") ensureCalls++;
        },
      },
      clientName: "test-app",
      clientVersion: "1.0.0",
      dial: async () => {
        throw new UntrustedHostError("not_private_socket", "bad perms");
      },
    });

    const { port1, port2 } = new MessageChannel();
    agent.appLink.attach(1, nodePort(port1));
    const client = new PortClient((m) => port2.postMessage(m));
    port2.on("message", (m) => client.handle(m));

    await expect(client.unary("/fugue.host.v1.HostService/HostStatus", new Uint8Array(0))).rejects.toMatchObject({ code: Code.Unavailable });
    expect(ensureCalls).toBe(0);
  });

  it("opens ClientKind.APP_BACKGROUND lease when set-background is true and drops app lease cleanly", async () => {
    host = await FakeHost.start();
    const h = host;
    agent = new HostlinkAgent({
      parent: { postMessage: () => undefined },
      clientName: "test-app",
      clientVersion: "1.0.0",
      dial: async () => net.connect(h.socketPath),
    });

    const { port1, port2 } = new MessageChannel();
    agent.appLink.attach(1, nodePort(port1));
    const client = new PortClient((m) => port2.postMessage(m));
    port2.on("message", (m) => client.handle(m));

    await client.unary("/fugue.host.v1.HostService/HostStatus", new Uint8Array(0));
    agent.handleMessage({ t: "set-background", enabled: true });
    await until(() => h.hellos.includes(ClientKind.APP_BACKGROUND));
    expect(h.hellos).toEqual([ClientKind.APP, ClientKind.APP_BACKGROUND]);

    agent.handleMessage({ t: "drop-app-lease" });
    expect(agent.appLink.isConnected()).toBe(false);
    agent.handleMessage({ t: "set-background", enabled: false });
  });

  it("queries active sessions and teams via HostBridge for the close-last-window guard", async () => {
    host = await FakeHost.start({
      sessions: [
        create(VendorSessionSchema, { sessionId: "s1", vendor: Vendor.CLAUDE, state: "running" }),
        create(VendorSessionSchema, { sessionId: "s2", vendor: Vendor.CLAUDE, state: "awaiting_approval" }),
        create(VendorSessionSchema, { sessionId: "s3", vendor: Vendor.CLAUDE, state: "ready" }),
        create(VendorSessionSchema, { sessionId: "s4", vendor: Vendor.CLAUDE, state: "closed" }),
      ],
      teams: [
        create(TeamSummarySchema, { teamId: "t1", state: "active", runningCount: 2 }),
        create(TeamSummarySchema, { teamId: "t2", state: "done", runningCount: 0 }),
      ],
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

    // While not yet connected, active work returns 0/0 without blocking.
    await expect(bridge.queryActiveWork()).resolves.toEqual({ activeSessions: 0, activeTeams: 0 });

    const { port1, port2 } = new MessageChannel();
    agent.appLink.attach(1, nodePort(port1));
    const client = new PortClient((m) => port2.postMessage(m));
    port2.on("message", (m) => client.handle(m));
    await client.unary("/fugue.host.v1.HostService/HostStatus", new Uint8Array(0));

    await expect(bridge.queryActiveWork()).resolves.toEqual({ activeSessions: 2, activeTeams: 1 });
  });
});

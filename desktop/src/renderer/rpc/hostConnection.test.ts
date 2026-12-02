// DA-E04 tests for HostConnectionManager: disconnect detection, lost-connection
// / reconnecting state, bounded exponential backoff, cursor catch-up without
// duplicate events or snapshot reloads, new-incarnation snapshot reload, and
// resync_required recovery.

import { MessageChannel } from "node:worker_threads";
import { create } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { afterEach, describe, expect, it } from "vitest";
import { SubscribeResponseSchema } from "../../gen/fugue/host/v1/event_pb";
import { HostStatusResponseSchema } from "../../gen/fugue/host/v1/status_pb";
import type { HostLink } from "../../hostlink/link";
import { nodePort } from "../../hostlink/ports";
import { FakeHost, type FakeHostOptions } from "../../testing/fakeHost";
import { newLink, sleep, until } from "../../testing/harness";
import {
  BACKOFF_BASE_MS,
  BACKOFF_MAX_MS,
  backoffForAttempt,
  type ConnectionClock,
  HostConnectionManager,
  type HostConnectionState,
  type TopicUpdate,
} from "./hostConnection";
import { WorkerLink } from "./link";
import type { MainToWorker, PortEnd, WorkerLike, WorkerToMain } from "./messages";
import { createWorkerTransport } from "./transport";
import { RpcWorkerCore } from "./workerCore";

let host: FakeHost | undefined;
let link: HostLink | undefined;
let manager: HostConnectionManager | undefined;

afterEach(async () => {
  await manager?.stop();
  manager = undefined;
  link?.close();
  link = undefined;
  await host?.stop();
  host = undefined;
});

function inProcessWorker(): WorkerLike {
  const listeners: ((e: { data: unknown }) => void)[] = [];
  const core = new RpcWorkerCore({ post: (message: WorkerToMain) => queueMicrotask(() => forEach(listeners, message)) });
  return {
    postMessage: (message: MainToWorker, transfer?: Transferable[]) => queueMicrotask(() => core.handle(message, (transfer ?? []) as unknown as PortEnd[])),
    addEventListener: (_type, listener) => void listeners.push(listener),
  };
}

function forEach(listeners: ((e: { data: unknown }) => void)[], data: unknown): void {
  for (const l of listeners) l({ data });
}

function fastClock(): { clock: ConnectionClock; delays: number[] } {
  const delays: number[] = [];
  return {
    delays,
    clock: {
      sleep(ms, signal) {
        delays.push(ms);
        if (signal.aborted) return Promise.resolve();
        return new Promise((resolve) => setTimeout(resolve, 10));
      },
    },
  };
}

async function setupTransport(options?: FakeHostOptions) {
  host = await FakeHost.start(options);
  link = newLink(() => host as FakeHost);
  const channel = new MessageChannel();
  link.attach(1, nodePort(channel.port1));
  const workerLink = new WorkerLink(inProcessWorker());
  workerLink.attachPort(channel.port2 as unknown as globalThis.MessagePort);
  return createWorkerTransport(workerLink);
}

describe("backoffForAttempt", () => {
  it("starts at 500ms, doubles per attempt, and caps at 10s", () => {
    expect([1, 2, 3, 4, 5, 6, 7].map(backoffForAttempt)).toEqual([BACKOFF_BASE_MS, 1000, 2000, 4000, 8000, BACKOFF_MAX_MS, BACKOFF_MAX_MS]);
  });
});

describe("HostConnectionManager (DA-E04)", () => {
  it("detects host drop, enters reconnecting state, restarts/reconnects, and catches up from cursor without duplicate or snapshot reload", async () => {
    let subCall = 0;
    let releaseKill: () => void = () => undefined;
    const readyToKill = new Promise<void>((r) => {
      releaseKill = r;
    });

    const transport = await setupTransport({
      hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "test-1", incarnationId: "inc-A" }),
      subscribe: async function* (_req, h) {
        subCall++;
        if (subCall === 1) {
          yield create(SubscribeResponseSchema, {
            kind: { case: "snapshot", value: { sequence: 10n, incarnationId: "inc-A", state: new Uint8Array([1]) } },
          });
          yield create(SubscribeResponseSchema, {
            kind: { case: "event", value: { sequence: 11n, type: "host.clients" } },
          });
          await readyToKill;
          h.kill();
          await sleep(1000);
          return;
        }
        yield create(SubscribeResponseSchema, {
          kind: { case: "event", value: { sequence: 12n, type: "host.clients" } },
        });
        yield create(SubscribeResponseSchema, {
          kind: { case: "event", value: { sequence: 13n, type: "host.clients" } },
        });
        await sleep(500);
      },
    });
    const socketPath = host?.socketPath as string;

    const { clock } = fastClock();
    manager = new HostConnectionManager({ transport, topics: ["host"], clock });
    const states: HostConnectionState[] = [];
    const updates: TopicUpdate[] = [];
    manager.onStateChange((s) => states.push(s));
    manager.onTopicUpdate((u) => updates.push(u));
    manager.start();

    await until(() => updates.some((u) => u.kind === "event" && u.sequence === 11n));
    expect(manager.cursorFor("host")).toEqual({ topic: "host", incarnationId: "inc-A", sequence: 11n });

    // Kill the host; manager must enter reconnecting state immediately.
    releaseKill();
    await until(() => states.some((s) => s.state === "reconnecting"));

    // Host comes back at the same socket with the same incarnation.
    host = await FakeHost.start({
      socketPath,
      hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "test-1", incarnationId: "inc-A" }),
      subscribe: async function* (req) {
        expect(req.cursor?.incarnationId).toBe("inc-A");
        expect(req.cursor?.sequence).toBe(11n);
        yield create(SubscribeResponseSchema, {
          kind: { case: "event", value: { sequence: 12n, type: "host.clients" } },
        });
        yield create(SubscribeResponseSchema, {
          kind: { case: "event", value: { sequence: 13n, type: "host.clients" } },
        });
        await sleep(500);
      },
    });

    await until(() => updates.some((u) => u.kind === "event" && u.sequence === 13n));

    // Only one snapshot was ever received (initial); catch-up events 12 and 13 followed 11 cleanly.
    const snapshots = updates.filter((u) => u.kind === "snapshot");
    const eventSeqs = updates.filter((u) => u.kind === "event").map((u) => u.sequence);
    expect(snapshots).toHaveLength(1);
    expect(eventSeqs).toEqual([11n, 12n, 13n]);
    expect(manager.cursorFor("host")).toEqual({ topic: "host", incarnationId: "inc-A", sequence: 13n });
    expect(states.map((s) => s.state)).toEqual(["connecting", "connected", "reconnecting", "connected"]);
  });

  it("reloads snapshot and updates incarnation when the host restarts with a new incarnation", async () => {
    let releaseKill: () => void = () => undefined;
    const readyToKill = new Promise<void>((r) => {
      releaseKill = r;
    });
    const transport = await setupTransport({
      hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "test-1", incarnationId: "inc-1" }),
      subscribe: async function* (_req, h) {
        yield create(SubscribeResponseSchema, {
          kind: { case: "snapshot", value: { sequence: 5n, incarnationId: "inc-1", state: new Uint8Array([1]) } },
        });
        await readyToKill;
        h.kill();
        await sleep(1000);
      },
    });
    const socketPath = host?.socketPath as string;

    const { clock } = fastClock();
    manager = new HostConnectionManager({ transport, topics: ["host"], clock });
    const updates: TopicUpdate[] = [];
    manager.onTopicUpdate((u) => updates.push(u));
    manager.start();

    await until(() => updates.some((u) => u.kind === "snapshot" && u.incarnationId === "inc-1"));
    releaseKill();

    await until(() => manager?.state().state === "reconnecting");

    host = await FakeHost.start({
      socketPath,
      hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "test-2", incarnationId: "inc-2" }),
      subscribe: async function* (req) {
        // Client sends its old cursor (inc-1); new host incarnation answers with a fresh snapshot.
        expect(req.cursor?.incarnationId).toBe("inc-1");
        yield create(SubscribeResponseSchema, {
          kind: { case: "snapshot", value: { sequence: 1n, incarnationId: "inc-2", state: new Uint8Array([2]) } },
        });
        await sleep(500);
      },
    });

    await until(() => updates.some((u) => u.kind === "snapshot" && u.incarnationId === "inc-2"));
    expect(manager.cursorFor("host")).toEqual({ topic: "host", incarnationId: "inc-2", sequence: 1n });
  });

  it("clears cursor and reloads a fresh snapshot when StreamEnd has resyncRequired=true", async () => {
    let subCalls = 0;
    const seenCursors: (bigint | undefined)[] = [];
    const transport = await setupTransport({
      subscribe: async function* (req) {
        subCalls++;
        seenCursors.push(req.cursor?.sequence);
        if (subCalls === 1) {
          yield create(SubscribeResponseSchema, {
            kind: { case: "snapshot", value: { sequence: 3n, incarnationId: "inc-B", state: new Uint8Array([1]) } },
          });
          yield create(SubscribeResponseSchema, {
            kind: { case: "end", value: { resyncRequired: true } },
          });
          return;
        }
        yield create(SubscribeResponseSchema, {
          kind: { case: "snapshot", value: { sequence: 20n, incarnationId: "inc-B", state: new Uint8Array([2]) } },
        });
        await sleep(500);
      },
    });

    const { clock } = fastClock();
    manager = new HostConnectionManager({ transport, topics: ["host"], clock });
    const updates: TopicUpdate[] = [];
    manager.onTopicUpdate((u) => updates.push(u));
    manager.start();

    await until(() => updates.some((u) => u.kind === "snapshot" && u.sequence === 20n));
    expect(updates.some((u) => u.kind === "resync" && u.topic === "host")).toBe(true);
    expect(seenCursors).toEqual([undefined, undefined]);
    expect(manager.cursorFor("host")).toEqual({ topic: "host", incarnationId: "inc-B", sequence: 20n });
  });

  it("freezes on incompatible or fatal refusal and recovers on manual retry", async () => {
    let fail = true;
    const transport = await setupTransport({
      hostStatus: () => {
        if (fail) throw new ConnectError("unsupported_version", Code.FailedPrecondition);
        return create(HostStatusResponseSchema, { hostVersion: "test-1", incarnationId: "inc-ok" });
      },
      subscribe: async function* () {
        yield create(SubscribeResponseSchema, {
          kind: { case: "snapshot", value: { sequence: 1n, incarnationId: "inc-ok" } },
        });
        await sleep(500);
      },
    });

    const { clock, delays } = fastClock();
    manager = new HostConnectionManager({ transport, topics: ["host"], clock });
    manager.start();

    await until(() => manager?.state().state === "incompatible");
    expect(delays).toHaveLength(0);

    fail = false;
    manager.retry();
    await until(() => manager?.state().state === "connected");
  });

  it("retries non-version FailedPrecondition errors instead of locking into incompatible", async () => {
    let calls = 0;
    const transport = await setupTransport({
      hostStatus: () => {
        calls++;
        if (calls === 1) throw new ConnectError("hello_first", Code.FailedPrecondition);
        return create(HostStatusResponseSchema, { hostVersion: "test-1", incarnationId: "inc-ok" });
      },
      subscribe: async function* () {
        yield create(SubscribeResponseSchema, {
          kind: { case: "snapshot", value: { sequence: 1n, incarnationId: "inc-ok" } },
        });
        await sleep(500);
      },
    });

    const { clock } = fastClock();
    manager = new HostConnectionManager({ transport, topics: ["host"], clock });
    const states: HostConnectionState[] = [];
    manager.onStateChange((s) => states.push(s));
    manager.start();

    await until(() => manager?.state().state === "connected");
    expect(states.some((s) => s.state === "incompatible")).toBe(false);
    expect(states.some((s) => s.state === "reconnecting" && s.reason === "hello_first")).toBe(true);
  });
});

describe("HostConnectionManager cursors", () => {
  async function connectedWithCursors() {
    const transport = await setupTransport({
      subscribe: async function* (req) {
        yield create(SubscribeResponseSchema, {
          kind: { case: "snapshot", value: { sequence: 4n, incarnationId: "inc-1", state: new Uint8Array([req.topic.length]) } },
        });
        await sleep(2000);
      },
    });
    manager = new HostConnectionManager({ transport, topics: ["host"], clock: fastClock().clock });
    manager.start();
    manager.addTopic("extra");
    await until(() => manager?.cursorFor("host") !== undefined && manager?.cursorFor("extra") !== undefined);
    return manager;
  }

  it("forgets every stored cursor on request, so the next subscribe starts from a snapshot", async () => {
    const m = await connectedWithCursors();
    m.forgetCursors();
    expect(m.cursorFor("host")).toBeUndefined();
    expect(m.cursorFor("extra")).toBeUndefined();
  });

  it("forgets the cursor of a topic that is removed", async () => {
    const m = await connectedWithCursors();
    m.removeTopic("extra");
    expect(m.cursorFor("extra")).toBeUndefined();
    expect(m.cursorFor("host")).toBeDefined();
  });
});

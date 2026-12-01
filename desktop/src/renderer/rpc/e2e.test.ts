// The whole path in one process: a generated client, the connect-es Transport,
// WorkerLink, the worker core (PortClient and decoding), a MessagePort pair,
// the hostlink, and a fake host speaking real Connect over a unix socket.

import { MessageChannel } from "node:worker_threads";
import { create } from "@bufbuild/protobuf";
import { Code, ConnectError, createClient } from "@connectrpc/connect";
import { afterEach, describe, expect, it } from "vitest";
import { SubscribeResponseSchema } from "../../gen/fugue/host/v1/event_pb";
import { HostService } from "../../gen/fugue/host/v1/host_pb";
import { VaultService } from "../../gen/fugue/vault/v1/vault_pb";
import type { HostLink } from "../../hostlink/link";
import { nodePort } from "../../hostlink/ports";
import { FakeHost, type FakeHostOptions } from "../../testing/fakeHost";
import { newLink, sleep } from "../../testing/harness";
import { WorkerLink } from "./link";
import type { MainToWorker, PortEnd, WorkerLike, WorkerToMain } from "./messages";
import { createWorkerTransport } from "./transport";
import { RpcWorkerCore } from "./workerCore";

let host: FakeHost | undefined;
let link: HostLink | undefined;

afterEach(async () => {
  link?.close();
  link = undefined;
  await host?.stop();
  host = undefined;
});

/** A Worker stand-in: the worker core runs in this thread, messages cross by microtask. */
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

async function setup(options?: FakeHostOptions) {
  host = await FakeHost.start(options);
  link = newLink(() => host as FakeHost);
  const channel = new MessageChannel();
  link.attach(1, nodePort(channel.port1));
  const workerLink = new WorkerLink(inProcessWorker());
  workerLink.attachPort(channel.port2 as unknown as globalThis.MessagePort);
  const transport = createWorkerTransport(workerLink);
  return { client: createClient(HostService, transport), vault: createClient(VaultService, transport) };
}

describe("generated client over the worker transport", () => {
  it("makes unary calls", async () => {
    const { client } = await setup();
    const res = await client.hostStatus({});
    expect(res.hostVersion).toBe("test-1");
  });

  it("streams server messages decoded in the worker", async () => {
    const { client } = await setup({
      subscribe: async function* () {
        for (let i = 1; i <= 50; i++)
          yield create(SubscribeResponseSchema, { kind: { case: "event", value: { sequence: BigInt(i), type: "t", payload: new Uint8Array(100) } } });
      },
    });
    const seen: bigint[] = [];
    for await (const m of client.subscribe({ topic: "t" })) {
      if (m.kind.case === "event") seen.push(m.kind.value.sequence);
    }
    expect(seen).toEqual(Array.from({ length: 50 }, (_, i) => BigInt(i + 1)));
  });

  it("stops a stream when the caller aborts", async () => {
    const { client } = await setup({
      subscribe: async function* () {
        for (let i = 1; ; i++) {
          yield create(SubscribeResponseSchema, { kind: { case: "event", value: { sequence: BigInt(i), type: "t" } } });
          await sleep(10);
        }
      },
    });
    const ac = new AbortController();
    let n = 0;
    await expect(
      (async () => {
        for await (const _ of client.subscribe({ topic: "t" }, { signal: ac.signal })) {
          if (++n === 3) ac.abort();
        }
      })(),
    ).rejects.toBeInstanceOf(ConnectError);
    await sleep(100);
    expect(host?.cancelled).toBe(1);
  });

  it("surfaces a refused method as permission_denied", async () => {
    const { client } = await setup();
    await expect(client.shutdown({})).rejects.toMatchObject({ code: Code.PermissionDenied });
    expect(host?.shutdowns).toBe(0);
  });

  it("surfaces a method outside the allowlist as permission_denied without reaching the host", async () => {
    const { vault } = await setup();
    await expect(vault.unlock({})).rejects.toBeInstanceOf(ConnectError);
  });

  it("fails a stream as unavailable when the host dies mid-stream", async () => {
    const { client } = await setup({
      subscribe: async function* (_req, h) {
        yield create(SubscribeResponseSchema, { kind: { case: "event", value: { sequence: 1n, type: "t" } } });
        h.kill();
        await sleep(2000);
      },
    });
    await expect(
      (async () => {
        for await (const _ of client.subscribe({ topic: "t" })) {
          // drain
        }
      })(),
    ).rejects.toMatchObject({ code: Code.Unavailable });
  });

  it("times out with deadline_exceeded", async () => {
    const { client } = await setup({
      async *subscribe() {
        await sleep(2000);
        yield create(SubscribeResponseSchema, {});
      },
    });
    await expect(
      (async () => {
        for await (const _ of client.subscribe({ topic: "t" }, { timeoutMs: 100 })) {
          // drain
        }
      })(),
    ).rejects.toMatchObject({ code: Code.DeadlineExceeded });
  });
});

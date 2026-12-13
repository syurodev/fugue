// A whole data layer against the fake host, over the real path: the generated
// clients, the worker transport, the hostlink and a fake host speaking Connect
// on a unix socket. Tests drive the host's side through TopicFeeds (what each
// Subscribe answers with, and the live events pushed afterwards) and its
// unary handlers.

import { MessageChannel } from "node:worker_threads";
import { create } from "@bufbuild/protobuf";
import { afterEach } from "vitest";
import { type SubscribeRequest, type SubscribeResponse, SubscribeResponseSchema } from "../../../gen/fugue/host/v1/event_pb";
import { HostStatusResponseSchema } from "../../../gen/fugue/host/v1/status_pb";
import type { HostLink } from "../../../hostlink/link";
import { nodePort } from "../../../hostlink/ports";
import { FakeHost, type FakeHostOptions } from "../../../testing/fakeHost";
import { newLink, until } from "../../../testing/harness";
import { type ConnectionClock, HostConnectionManager } from "../../rpc/hostConnection";
import { WorkerLink } from "../../rpc/link";
import type { MainToWorker, PortEnd, WorkerLike, WorkerToMain } from "../../rpc/messages";
import { createWorkerTransport } from "../../rpc/transport";
import { RpcWorkerCore } from "../../rpc/workerCore";
import { createHostData, type HostData, type HostDataOptions } from "..";

/** One open Subscribe stream: an async queue the test pushes messages into. */
class Channel {
  private readonly queue: SubscribeResponse[] = [];
  private wake: (() => void) | null = null;
  private done = false;

  push(message: SubscribeResponse): void {
    this.queue.push(message);
    this.wake?.();
  }

  close(): void {
    this.done = true;
    this.wake?.();
  }

  async *messages(): AsyncGenerator<SubscribeResponse> {
    for (;;) {
      const next = this.queue.shift();
      if (next) {
        yield next;
        continue;
      }
      if (this.done) return;
      await new Promise<void>((resolve) => {
        this.wake = resolve;
      });
      this.wake = null;
    }
  }
}

/** The host's Subscribe: what a new stream starts with, and the live pushes after it. */
export class TopicFeeds {
  readonly requests: SubscribeRequest[] = [];
  private readonly open = new Map<string, Set<Channel>>();
  /** The messages a new stream on a topic starts with, typically the snapshot. */
  initial: (request: SubscribeRequest) => SubscribeResponse[] = () => [];

  readonly subscribe = (request: SubscribeRequest): AsyncIterable<SubscribeResponse> => {
    this.requests.push(request);
    const channel = new Channel();
    const set = this.open.get(request.topic) ?? new Set<Channel>();
    set.add(channel);
    this.open.set(request.topic, set);
    for (const message of this.initial(request)) channel.push(message);
    return channel.messages();
  };

  /** Pushes to every open stream on the topic. */
  push(topic: string, message: SubscribeResponse): void {
    for (const channel of this.open.get(topic) ?? []) channel.push(message);
  }

  /** Ends the topic's streams the way a host does when a client fell too far behind: resync_required, then close. */
  resync(topic: string): void {
    for (const channel of this.open.get(topic) ?? []) {
      channel.push(resyncMessage());
      channel.close();
    }
    this.open.delete(topic);
  }

  subscribedTo(topic: string): number {
    return this.requests.filter((r) => r.topic === topic).length;
  }

  closeAll(): void {
    for (const set of this.open.values()) for (const channel of set) channel.close();
  }
}

export const eventMessage = (sequence: number, type: string, payload: Uint8Array) =>
  create(SubscribeResponseSchema, { kind: { case: "event", value: { sequence: BigInt(sequence), type, payload } } });

export const snapshotMessage = (sequence: number, incarnationId: string, state: Uint8Array) =>
  create(SubscribeResponseSchema, { kind: { case: "snapshot", value: { sequence: BigInt(sequence), incarnationId, state } } });

export const resyncMessage = () => create(SubscribeResponseSchema, { kind: { case: "end", value: { resyncRequired: true } } });

function inProcessWorker(): WorkerLike {
  const listeners: ((e: { data: unknown }) => void)[] = [];
  const core = new RpcWorkerCore({
    post: (message: WorkerToMain) =>
      queueMicrotask(() => {
        for (const l of listeners) l({ data: message });
      }),
  });
  return {
    postMessage: (message: MainToWorker, transfer?: Transferable[]) => queueMicrotask(() => core.handle(message, (transfer ?? []) as unknown as PortEnd[])),
    addEventListener: (_type, listener) => void listeners.push(listener),
  };
}

const instantClock: ConnectionClock = {
  sleep(_ms, signal) {
    if (signal.aborted) return Promise.resolve();
    return new Promise((resolve) => setTimeout(resolve, 5));
  },
};

export interface DataLayer {
  readonly feeds: TopicFeeds;
  readonly data: HostData;
  readonly manager: HostConnectionManager;
  /** The incarnation HostStatus answers with; change it before `restartHost`. */
  incarnation: string;
  host(): FakeHost;
  /** Kills the host and starts a new one on the same socket. */
  restartHost(options?: FakeHostOptions): Promise<void>;
  /** Resolves once the manager reports connected. */
  connected(): Promise<void>;
}

let cleanups: (() => Promise<void> | void)[] = [];

afterEach(async () => {
  const run = cleanups;
  cleanups = [];
  for (const cleanup of run.reverse()) await cleanup();
});

/** `initial` is what the first Subscribes start with; topics the data layer opens at start need it before the first connect. */
export async function startDataLayer(
  options: Omit<FakeHostOptions, "subscribe" | "hostStatus"> = {},
  initial?: TopicFeeds["initial"],
  dataOptions?: Pick<HostDataOptions, "newLoginCodeCommandId" | "onDecodeError" | "agentUiClaim">,
): Promise<DataLayer> {
  const feeds = new TopicFeeds();
  if (initial) feeds.initial = initial;
  const layer = { incarnation: "inc-A" };
  const hostOptions = (extra: FakeHostOptions = {}): FakeHostOptions => ({
    ...options,
    ...extra,
    hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "test-1", incarnationId: layer.incarnation }),
    subscribe: (request) => feeds.subscribe(request),
  });
  let host = await FakeHost.start(hostOptions());
  const link: HostLink = newLink(() => host);
  const channel = new MessageChannel();
  link.attach(1, nodePort(channel.port1));
  const workerLink = new WorkerLink(inProcessWorker());
  workerLink.attachPort(channel.port2 as unknown as globalThis.MessagePort);
  const transport = createWorkerTransport(workerLink);

  const manager = new HostConnectionManager({ transport, clock: instantClock });
  const data = createHostData({ transport, manager, agentUiClaim: async () => true, ...dataOptions });
  const stopData = data.start();
  manager.start();

  cleanups.push(async () => {
    stopData();
    await manager.stop();
    feeds.closeAll();
    link.close();
    await host.stop();
  });

  const socketPath = host.socketPath;
  return {
    feeds,
    data,
    manager,
    get incarnation() {
      return layer.incarnation;
    },
    set incarnation(value: string) {
      layer.incarnation = value;
    },
    host: () => host,
    async restartHost(extra) {
      host.kill();
      feeds.closeAll();
      host = await FakeHost.start({ ...hostOptions(extra), socketPath });
    },
    connected: () => until(() => manager.state().state === "connected"),
  };
}

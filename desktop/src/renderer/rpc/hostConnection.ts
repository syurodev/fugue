// Renderer connection & subscription manager (DA-E04): maintains the UI's
// host connection state, detects disconnects via the `host` topic stream,
// reconnects with bounded exponential backoff, and resumes every subscribed
// topic from its stored cursor (or reloads a fresh snapshot on resync_required).

import { create } from "@bufbuild/protobuf";
import { Code, ConnectError, createClient, type Transport } from "@connectrpc/connect";
import { type EventCursor, EventCursorSchema } from "../../gen/fugue/host/v1/event_pb";
import { HostService } from "../../gen/fugue/host/v1/host_pb";

export const BACKOFF_BASE_MS = 500;
export const BACKOFF_MAX_MS = 10_000;
const DEFAULT_HOST_STATUS_TIMEOUT_MS = 10_000;

export function backoffForAttempt(attempt: number): number {
  if (attempt <= 1) return BACKOFF_BASE_MS;
  return Math.min(BACKOFF_MAX_MS, BACKOFF_BASE_MS * 2 ** Math.min(attempt - 1, 10));
}

export type HostConnectionState =
  | { readonly state: "connecting" }
  | { readonly state: "connected"; readonly hostVersion: string; readonly incarnationId: string }
  | { readonly state: "reconnecting"; readonly reason: string; readonly attempt: number }
  | { readonly state: "disconnected"; readonly reason: string }
  | { readonly state: "incompatible"; readonly reason: string };

export type TopicUpdate =
  | { readonly kind: "snapshot"; readonly topic: string; readonly sequence: bigint; readonly incarnationId: string; readonly state: Uint8Array }
  | { readonly kind: "event"; readonly topic: string; readonly sequence: bigint; readonly type: string; readonly payload: Uint8Array }
  | { readonly kind: "resync"; readonly topic: string };

export interface StoredCursor {
  readonly topic: string;
  readonly incarnationId: string;
  readonly sequence: bigint;
}

export interface ConnectionClock {
  sleep(ms: number, signal: AbortSignal): Promise<void>;
}

const realClock: ConnectionClock = {
  sleep(ms, signal) {
    if (signal.aborted) return Promise.resolve();
    return new Promise((resolve) => {
      const timer = setTimeout(() => {
        signal.removeEventListener("abort", onAbort);
        resolve();
      }, ms);
      const onAbort = () => {
        clearTimeout(timer);
        resolve();
      };
      signal.addEventListener("abort", onAbort, { once: true });
    });
  },
};

export interface HostConnectionManagerOptions {
  readonly transport: Transport;
  readonly topics?: readonly string[];
  readonly clock?: ConnectionClock;
  readonly hostStatusTimeoutMs?: number;
}

const FATAL_REASON_PATTERNS: readonly string[] = [
  "untrusted host (",
  "unsafe host executable",
  "data directory in use",
  "data directory schema not supported",
  "host startup timed out",
];

function classifyFailure(err: unknown): { kind: "incompatible" | "fatal" | "transient"; reason: string } {
  const connectErr = err instanceof ConnectError ? err : null;
  const reason = connectErr ? connectErr.rawMessage : err instanceof Error ? err.message : String(err);
  if (reason.includes("unsupported_version") || reason.includes("incompatible") || reason.includes("no Host API version in common")) {
    return { kind: "incompatible", reason };
  }
  if (connectErr?.code === Code.PermissionDenied || FATAL_REASON_PATTERNS.some((p) => reason.includes(p))) {
    return { kind: "fatal", reason };
  }
  return { kind: "transient", reason: reason || "connection lost" };
}

export class HostConnectionManager {
  private readonly client: ReturnType<typeof createClient<typeof HostService>>;
  private readonly clock: ConnectionClock;
  private readonly hostStatusTimeoutMs: number;
  private readonly baseTopics: readonly string[];
  private readonly dynamicTopics = new Set<string>();
  private readonly cursors = new Map<string, StoredCursor>();
  private readonly stateListeners = new Set<(state: HostConnectionState) => void>();
  private readonly topicListeners = new Set<(update: TopicUpdate) => void>();

  private currentState: HostConnectionState = { state: "connecting" };
  private runAbort: AbortController | null = null;
  private loopPromise: Promise<void> | null = null;
  private activeStreamAbort: AbortController | null = null;
  private failActiveConnection: ((reason: string) => void) | null = null;
  private activeStreams = new Map<string, AbortController>();

  constructor(options: HostConnectionManagerOptions) {
    this.client = createClient(HostService, options.transport);
    this.clock = options.clock ?? realClock;
    this.hostStatusTimeoutMs = options.hostStatusTimeoutMs ?? DEFAULT_HOST_STATUS_TIMEOUT_MS;
    this.baseTopics = options.topics ?? ["host"];
  }

  state(): HostConnectionState {
    return this.currentState;
  }

  cursorFor(topic: string): StoredCursor | undefined {
    return this.cursors.get(topic);
  }

  /**
   * Forgets every stored cursor, so each topic's next subscribe starts from a
   * fresh snapshot. The owner calls it when it drops its state, for example
   * when the host came back as a new incarnation.
   */
  forgetCursors(): void {
    this.cursors.clear();
  }

  onStateChange(listener: (state: HostConnectionState) => void): () => void {
    this.stateListeners.add(listener);
    listener(this.currentState);
    return () => {
      this.stateListeners.delete(listener);
    };
  }

  onTopicUpdate(listener: (update: TopicUpdate) => void): () => void {
    this.topicListeners.add(listener);
    return () => {
      this.topicListeners.delete(listener);
    };
  }

  addTopic(topic: string): void {
    if (!topic) return;
    const isNew = !this.dynamicTopics.has(topic) && !this.baseTopics.includes(topic);
    this.dynamicTopics.add(topic);
    if (isNew && this.activeStreamAbort && !this.activeStreamAbort.signal.aborted && !this.activeStreams.has(topic)) {
      this.startTopicStream(topic, this.activeStreamAbort);
    }
  }

  removeTopic(topic: string): void {
    this.dynamicTopics.delete(topic);
    // A topic added again starts from a fresh snapshot, not from a position the
    // caller no longer holds state for.
    this.cursors.delete(topic);
    const ac = this.activeStreams.get(topic);
    if (ac) {
      this.activeStreams.delete(topic);
      ac.abort();
    }
  }

  start(): void {
    if (this.runAbort) return;
    const ac = new AbortController();
    this.runAbort = ac;
    this.loopPromise = this.run(ac.signal);
  }

  retry(): void {
    void this.stop().then(() => {
      this.setState({ state: "connecting" });
      this.start();
    });
  }

  async stop(): Promise<void> {
    const ac = this.runAbort;
    const loop = this.loopPromise;
    this.runAbort = null;
    this.loopPromise = null;
    this.activeStreamAbort?.abort();
    this.activeStreamAbort = null;
    this.activeStreams.clear();
    ac?.abort();
    await loop;
  }

  private setState(next: HostConnectionState): void {
    const prev = this.currentState;
    if (JSON.stringify(prev) === JSON.stringify(next)) return;
    this.currentState = next;
    for (const listener of this.stateListeners) listener(next);
  }

  private emitTopic(update: TopicUpdate): void {
    for (const listener of this.topicListeners) listener(update);
  }

  private allTopics(): string[] {
    const set = new Set<string>(this.baseTopics);
    for (const topic of this.dynamicTopics) set.add(topic);
    return [...set];
  }

  private async run(signal: AbortSignal): Promise<void> {
    this.setState({ state: "connecting" });
    let attempt = 0;

    while (!signal.aborted) {
      try {
        const status = await this.client.hostStatus({}, { signal, timeoutMs: this.hostStatusTimeoutMs });
        if (signal.aborted) return;
        attempt = 0;
        this.setState({
          state: "connected",
          hostVersion: status.hostVersion,
          incarnationId: status.incarnationId,
        });

        const dropReason = await this.runStreamsUntilDisconnect(signal);
        if (signal.aborted) return;

        attempt = 1;
        this.setState({ state: "reconnecting", reason: dropReason, attempt });
        await this.clock.sleep(backoffForAttempt(attempt), signal);
      } catch (err) {
        if (signal.aborted) return;
        const failure = classifyFailure(err);
        if (failure.kind === "incompatible") {
          this.setState({ state: "incompatible", reason: failure.reason });
          return;
        }
        if (failure.kind === "fatal") {
          this.setState({ state: "disconnected", reason: failure.reason });
          return;
        }
        attempt++;
        this.setState({ state: "reconnecting", reason: failure.reason, attempt });
        await this.clock.sleep(backoffForAttempt(attempt), signal);
      }
    }
  }

  private runStreamsUntilDisconnect(parentSignal: AbortSignal): Promise<string> {
    const groupAc = new AbortController();
    this.activeStreamAbort = groupAc;

    return new Promise<string>((resolve) => {
      let settled = false;
      const failConnection = (reason: string) => {
        if (settled) return;
        settled = true;
        parentSignal.removeEventListener("abort", onParentAbort);
        this.failActiveConnection = null;
        this.activeStreamAbort = null;
        this.activeStreams.clear();
        groupAc.abort();
        resolve(reason);
      };
      const onParentAbort = () => failConnection("stopped");
      this.failActiveConnection = failConnection;

      if (parentSignal.aborted) {
        failConnection("stopped");
        return;
      }
      parentSignal.addEventListener("abort", onParentAbort, { once: true });

      const topics = this.allTopics();
      if (topics.length === 0) {
        topics.push("host");
      }
      for (const topic of topics) {
        this.startTopicStream(topic, groupAc);
      }
    });
  }

  private startTopicStream(topic: string, groupAc: AbortController): void {
    const topicAc = new AbortController();
    const onGroupAbort = () => topicAc.abort();
    groupAc.signal.addEventListener("abort", onGroupAbort, { once: true });
    this.activeStreams.set(topic, topicAc);

    void this.pumpTopic(topic, topicAc.signal, groupAc.signal).then((outcome) => {
      groupAc.signal.removeEventListener("abort", onGroupAbort);
      if (this.activeStreams.get(topic) === topicAc) {
        this.activeStreams.delete(topic);
      }
      if (groupAc.signal.aborted || topicAc.signal.aborted) return;

      if (outcome.kind === "restart_in_place") {
        if (outcome.resync) {
          this.cursors.delete(topic);
          this.emitTopic({ kind: "resync", topic });
        }
        void this.clock.sleep(backoffForAttempt(1), groupAc.signal).then(() => {
          if (!groupAc.signal.aborted && (this.baseTopics.includes(topic) || this.dynamicTopics.has(topic))) {
            this.startTopicStream(topic, groupAc);
          }
        });
        return;
      }

      this.failActiveConnection?.(outcome.reason);
    });
  }

  private async pumpTopic(
    topic: string,
    topicSignal: AbortSignal,
    groupSignal: AbortSignal,
  ): Promise<{ kind: "restart_in_place"; resync: boolean } | { kind: "transport_drop"; reason: string }> {
    const stored = this.cursors.get(topic);
    const cursor: EventCursor | undefined = stored
      ? create(EventCursorSchema, {
          topic: stored.topic,
          incarnationId: stored.incarnationId,
          sequence: stored.sequence,
        })
      : undefined;

    let resyncRequired = false;
    let sawCleanEnd = false;

    try {
      for await (const msg of this.client.subscribe({ topic, cursor }, { signal: topicSignal })) {
        if (topicSignal.aborted || groupSignal.aborted) {
          return { kind: "transport_drop", reason: "cancelled" };
        }
        switch (msg.kind.case) {
          case "snapshot": {
            const snap = msg.kind.value;
            this.cursors.set(topic, {
              topic,
              incarnationId: snap.incarnationId,
              sequence: snap.sequence,
            });
            this.emitTopic({
              kind: "snapshot",
              topic,
              sequence: snap.sequence,
              incarnationId: snap.incarnationId,
              state: snap.state,
            });
            break;
          }
          case "event": {
            const ev = msg.kind.value;
            const prev = this.cursors.get(topic);
            this.cursors.set(topic, {
              topic,
              incarnationId: prev?.incarnationId ?? "",
              sequence: ev.sequence,
            });
            this.emitTopic({
              kind: "event",
              topic,
              sequence: ev.sequence,
              type: ev.type,
              payload: ev.payload,
            });
            break;
          }
          case "end": {
            sawCleanEnd = true;
            resyncRequired = msg.kind.value.resyncRequired;
            break;
          }
        }
      }
      // Stream ended with a clean end-stream envelope (StreamEnd or bare end).
      return { kind: "restart_in_place", resync: resyncRequired && sawCleanEnd };
    } catch (err) {
      if (topicSignal.aborted || groupSignal.aborted) {
        return { kind: "transport_drop", reason: "cancelled" };
      }
      const failure = classifyFailure(err);
      return { kind: "transport_drop", reason: failure.reason };
    }
  }
}

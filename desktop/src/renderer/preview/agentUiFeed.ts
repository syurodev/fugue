// The live `ui:<workspace_id>` events of a preview host (FUG-303). A spec pushes a request the way the host's event
// stream would deliver it; nothing is buffered for a window that is not listening, as on the real topic.

import { create } from "@bufbuild/protobuf";
import { type SubscribeResponse, SubscribeResponseSchema } from "../../gen/fugue/host/v1/event_pb";

/** What a spec sends: the host's request shape, with the expiry given as seconds from now. */
export interface PreviewAgentRequest {
  readonly kind: "open" | "prefill";
  readonly screen: string;
  readonly item_id?: string;
  readonly draft?: Readonly<Record<string, string>>;
  readonly session_id?: string;
  readonly session_label?: string;
  readonly request_id?: string;
  readonly expires_in_s?: number;
}

export interface UiFeed {
  /** Pushes a request to the windows listening to the workspace's ui topic. */
  push(workspaceId: string, request: PreviewAgentRequest): void;
  /** The live events of one ui topic, until the stream is cancelled. */
  stream(topic: string, signal: AbortSignal): AsyncGenerator<SubscribeResponse>;
}

export function createUiFeed(now: () => number = Date.now): UiFeed {
  const listeners = new Map<string, Set<(message: SubscribeResponse) => void>>();
  let sequence = 1;
  let counter = 0;
  return {
    push(workspaceId, request) {
      const wire = {
        kind: request.kind,
        screen: request.screen,
        ...(request.item_id ? { item_id: request.item_id } : {}),
        ...(request.draft ? { draft: request.draft } : {}),
        session_id: request.session_id ?? "session-1",
        session_label: request.session_label ?? "Claude #2",
        request_id: request.request_id ?? `req-${++counter}`,
        expires_at: new Date(now() + (request.expires_in_s ?? 30) * 1000).toISOString(),
      };
      sequence += 1;
      const message = create(SubscribeResponseSchema, {
        kind: { case: "event", value: { sequence: BigInt(sequence), type: "ui.request", payload: new TextEncoder().encode(JSON.stringify(wire)) } },
      });
      for (const listener of listeners.get(`ui:${workspaceId}`) ?? []) listener(message);
    },
    async *stream(topic, signal) {
      const queue: SubscribeResponse[] = [];
      let wake: (() => void) | null = null;
      const listener = (message: SubscribeResponse) => {
        queue.push(message);
        wake?.();
      };
      const set = listeners.get(topic) ?? new Set();
      set.add(listener);
      listeners.set(topic, set);
      const stop = () => wake?.();
      signal.addEventListener("abort", stop, { once: true });
      try {
        while (!signal.aborted) {
          const next = queue.shift();
          if (next) {
            yield next;
            continue;
          }
          await new Promise<void>((resolve) => {
            wake = resolve;
          });
          wake = null;
        }
      } finally {
        set.delete(listener);
        signal.removeEventListener("abort", stop);
      }
    },
  };
}

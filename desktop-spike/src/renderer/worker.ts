/// <reference lib="webworker" />
// Variant B renderer worker. Owns the MessagePort to the utility process,
// reassembles Connect envelopes, decodes protobuf, keeps the transcript model
// and sends only a compact window of rows to the UI thread.
import { create, fromBinary, toBinary, type DescMessage, type Message } from "@bufbuild/protobuf";
import { SubscribeRequestSchema, SubscribeResponseSchema } from "../gen/fugue/host/v1/event_pb";
import { TranscriptItemResponseSchema, TranscriptPageResponseSchema } from "../gen/fugue/transcript/v1/transcript_pb";
import { ListWorkspaceDirResponseSchema, ReadWorkspaceFileResponseSchema } from "../gen/fugue/workspace/v1/workspace_pb";
import { PortClient } from "../shared/portclient";
import type { PortReq, PortRes } from "../shared/protocol";
import { TranscriptModel, type VmPush } from "./model";

const outputs = new Map<string, DescMessage>([
  ["/fugue.transcript.v1.TranscriptService/TranscriptItem", TranscriptItemResponseSchema],
  ["/fugue.transcript.v1.TranscriptService/TranscriptPage", TranscriptPageResponseSchema],
  ["/fugue.workspace.v1.WorkspaceService/ReadWorkspaceFile", ReadWorkspaceFileResponseSchema],
  ["/fugue.workspace.v1.WorkspaceService/ListWorkspaceDir", ListWorkspaceDirResponseSchema],
]);

const ctx = self as unknown as DedicatedWorkerGlobalScope;
let port: MessagePort | null = null;
let client: PortClient | null = null;
const models = new Map<string, { m: TranscriptModel; start: number; end: number; dirty: boolean }>();
const credits = new Map<number, { n: number; wake: (() => void) | null }>();
const aborts = new Map<number, AbortController>();

function bytesOf(m: Message): ArrayBuffer[] {
  // Large bytes fields move to the UI thread without a copy.
  const out: ArrayBuffer[] = [];
  const visit = (v: unknown, depth: number) => {
    if (v instanceof Uint8Array) {
      if (v.byteLength > 65536 && v.byteOffset === 0 && v.buffer instanceof ArrayBuffer && v.buffer.byteLength === v.byteLength) out.push(v.buffer);
    } else if (v && typeof v === "object" && depth < 3) for (const x of Object.values(v)) visit(x, depth + 1);
  };
  visit(m, 0);
  return out;
}

function flushVm(): void {
  for (const [topic, s] of models) {
    if (!s.dirty) continue;
    s.dirty = false;
    const total = s.m.items.length;
    const end = s.end > 0 ? s.end : total;
    const start = s.end > 0 ? s.start : Math.max(0, total - 40);
    const push: VmPush = { t: "vm", topic, count: total, start, rows: s.m.rows(start, end), stamps: s.m.stamps.splice(0), snapshotBytes: s.m.snapshotBytes };
    ctx.postMessage(push);
  }
}
setInterval(flushVm, 16);

async function pumpStream(id: number, path: string, body: Uint8Array): Promise<void> {
  const ac = new AbortController();
  aborts.set(id, ac);
  const credit = { n: 32, wake: null as (() => void) | null };
  credits.set(id, credit);
  const topic = fromBinary(SubscribeRequestSchema, body).topic;
  const slot = topic.startsWith("transcript:") ? models.get(topic) ?? { m: new TranscriptModel(), start: 0, end: 0, dirty: false } : undefined;
  if (slot) models.set(topic, slot);
  try {
    for await (const { data } of client!.stream(path, body, ac.signal)) {
      const msg = fromBinary(SubscribeResponseSchema, data);
      if (slot) {
        const k = msg.kind;
        if (k.case === "snapshot") {
          slot.m.applySnapshot(k.value.state, k.value.sequence, k.value.incarnationId);
          k.value.state = new Uint8Array(0);
        } else if (k.case === "event") {
          slot.m.applyEvent(k.value.type, k.value.payload, k.value.sequence);
          k.value.payload = new Uint8Array(0);
        }
        slot.dirty = true;
      }
      // Hold the next pull until the UI thread has credit: this is what
      // propagates a slow consumer back to the HTTP/2 stream.
      while (credit.n <= 0) await new Promise<void>((r) => (credit.wake = r));
      credit.n--;
      ctx.postMessage({ t: "msg", id, msg }, bytesOf(msg));
    }
    ctx.postMessage({ t: "done", id });
  } catch (e) {
    ctx.postMessage({ t: "error", id, code: (e as { code?: number }).code ?? 2, message: String((e as Error).message) });
  } finally {
    credits.delete(id);
    aborts.delete(id);
  }
}

ctx.onmessage = (ev: MessageEvent) => {
  const m = ev.data as { t: string; [k: string]: any };
  switch (m.t) {
    case "port": {
      port = ev.ports[0]!;
      const c = new PortClient((r: PortReq) => port!.postMessage(r));
      client = c;
      port.onmessage = (e) => c.handle(e.data as PortRes);
      ctx.postMessage({ t: "ready" });
      return;
    }
    case "unary":
      client!.unary(m.path, m.body).then(
        (bytes) => {
          const msg = fromBinary(outputs.get(m.path)!, bytes);
          ctx.postMessage({ t: "unary", id: m.id, msg }, bytesOf(msg));
        },
        (e) => ctx.postMessage({ t: "error", id: m.id, code: e.code ?? 2, message: String(e.message) }),
      );
      return;
    case "stream":
      void pumpStream(m.id, m.path, m.body);
      return;
    case "ack": {
      const c = credits.get(m.id);
      if (c) {
        c.n += m.n;
        c.wake?.();
        c.wake = null;
      }
      return;
    }
    case "cancel":
      aborts.get(m.id)?.abort();
      return;
    case "window": {
      const s = models.get(m.topic);
      if (s) {
        s.start = m.start;
        s.end = m.end;
        s.dirty = true;
      }
      return;
    }
    case "recvlat":
      ctx.postMessage({ t: "recvlat", topic: m.topic, lat: models.get(m.topic)?.m.recvLat ?? [] });
      return;
    case "s0":
      void runS0(m.sizes as number[], ev.ports[0]!);
      return;
  }
};

// ---- S0: MessagePort microbench, run from the worker --------------------
async function runS0(sizes: number[], utilityPort: MessagePort): Promise<void> {
  const results: Record<string, unknown>[] = [];
  utilityPort.start();
  for (const size of sizes) {
    for (const transfer of [false, true]) {
      const count = Math.max(8, Math.min(20000, Math.floor((256 << 20) / size)));
      const r = await new Promise<Record<string, unknown>>((resolve) => {
        let got = 0, bytes = 0, t0 = 0;
        utilityPort.onmessage = (e) => {
          const d = e.data as { t: string; error?: string; buf?: Uint8Array };
          if (d.t === "unsupported") return resolve({ path: "utility->worker", size, transfer, unsupported: d.error });
          if (d.t === "chunk") {
            if (got === 0) t0 = performance.now();
            got++;
            bytes += d.buf!.byteLength;
            if (got === count) {
              const s = (performance.now() - t0) / 1000;
              resolve({ path: "utility->worker", size, transfer, count, msgPerSec: Math.round(count / s), MBps: Math.round(bytes / 1048576 / s) });
            }
          }
        };
        utilityPort.postMessage({ t: "run", size, count, transfer });
      });
      results.push(r);
    }
    // worker -> UI thread inside the renderer, copy vs transfer.
    for (const transfer of [false, true]) {
      const count = Math.max(8, Math.min(20000, Math.floor((256 << 20) / size)));
      const mc = new MessageChannel();
      ctx.postMessage({ t: "s0-sink", count }, [mc.port2]);
      const t0 = performance.now();
      for (let i = 0; i < count; i++) {
        const buf = new Uint8Array(size);
        mc.port1.postMessage({ buf }, transfer ? [buf.buffer] : []);
      }
      const s = await new Promise<number>((r) => (mc.port1.onmessage = (e) => r(e.data as number)));
      void s;
      const secs = (performance.now() - t0) / 1000;
      results.push({ path: "worker->ui-thread", size, transfer, count, msgPerSec: Math.round(count / secs), MBps: Math.round((count * size) / 1048576 / secs) });
    }
  }
  ctx.postMessage({ t: "s0-done", results });
}

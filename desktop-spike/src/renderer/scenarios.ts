import { createClient } from "@connectrpc/connect";
import { HostService } from "../gen/fugue/host/v1/host_pb";
import { TranscriptService } from "../gen/fugue/transcript/v1/transcript_pb";
import { WorkspaceService } from "../gen/fugue/workspace/v1/workspace_pb";
import type { AppHandle } from "./app";
import type { WorkerLink } from "./link";
import { Collector, lat, sleep } from "./metrics";
import { LocalStore, WorkerStore, type RowStore } from "./store";
import type { Transport } from "@connectrpc/connect";

export interface Ctx {
  variant: "A" | "B";
  params: Record<string, string>;
  transport: Transport;
  workerLink?: WorkerLink;
  ui: AppHandle;
  collector: Collector;
  fugue: Window["fugue"];
  getPort(purpose: string): Promise<MessagePort>;
}

const num = (c: Ctx, k: string, d: number) => Number(c.params[k] ?? d);

function makeStore(c: Ctx, topic: string): RowStore {
  return c.variant === "A" ? new LocalStore() : new WorkerStore(c.workerLink!, topic);
}

/** Subscribes through the generated client; the store decides what to decode. */
async function consume(c: Ctx, topic: string, store: RowStore, signal: AbortSignal): Promise<void> {
  const host = createClient(HostService, c.transport);
  try {
    for await (const r of host.subscribe({ topic }, { signal })) store.applyResponse(r);
  } catch (e) {
    if (!signal.aborted) throw e;
  }
}

async function until(f: () => boolean, ms: number): Promise<boolean> {
  const t0 = performance.now();
  while (!f()) {
    if (performance.now() - t0 > ms) return false;
    await sleep(5);
  }
  return true;
}

export async function s1(c: Ctx) {
  const runs: unknown[] = [];
  for (const items of (c.params.items ?? "2000,10000").split(",").map(Number)) {
    const topic = `transcript:s1-${items}?items=${items}`;
    const store = makeStore(c, topic);
    if (store instanceof WorkerStore) c.workerLink!.onVm((p) => store.onPush(p));
    let paintedAt = 0;
    c.collector.start(c.ui.input());
    const t0 = performance.now();
    c.ui.setPanes([{ store, onFirstPaint: (t) => (paintedAt = t) }]);
    const ac = new AbortController();
    const done = consume(c, topic, store, ac.signal);
    const ok = await until(() => paintedAt > 0, 30000);
    await sleep(800);
    const m = c.collector.stop();
    ac.abort();
    await done.catch(() => {});
    c.ui.setPanes([]);
    await sleep(200);
    runs.push({ items, snapshotBytes: store.snapshotBytes(), firstWindowPaintMs: ok ? Math.round(paintedAt - t0) : null, ...m });
  }
  return { runs };
}

export async function s2(c: Ctx) {
  const dur = num(c, "dur", 15);
  const topics = Array.from({ length: 6 }, (_, i) => `transcript:s2-${i}?items=200&cps=${num(c, "cps", 3000)}&evps=2&dur=${dur}`);
  const stores = topics.map((t) => makeStore(c, t));
  if (c.variant === "B") c.workerLink!.onVm((p) => stores.forEach((s) => (s as WorkerStore).onPush(p)));
  c.collector.start(c.ui.input());
  c.ui.setPanes(stores.map((store) => ({ store })));
  const ac = new AbortController();
  await Promise.all(topics.map((t, i) => consume(c, t, stores[i]!, ac.signal)));
  const m = c.collector.stop();
  const recv = (await Promise.all(stores.map((s) => s.recvLatencies()))).flat();
  c.ui.setPanes([]);
  return { sessions: 6, charsPerSecEach: num(c, "cps", 3000), hostToRecvMs: lat(recv), ...m };
}

export async function s3(c: Ctx) {
  const tr = createClient(TranscriptService, c.transport);
  const ws = createClient(WorkspaceService, c.transport);
  const runs: unknown[] = [];
  const cases: [string, () => Promise<number>][] = [
    ["content_json 1MB", async () => (await tr.transcriptItem({ sessionId: "s", itemId: "blob-1" })).item!.contentJson.length],
    ["content_json 5MB", async () => (await tr.transcriptItem({ sessionId: "s", itemId: "blob-5" })).item!.contentJson.length],
    ["content_json 20MB", async () => (await tr.transcriptItem({ sessionId: "s", itemId: "blob-20" })).item!.contentJson.length],
    ["file 1MiB", async () => (await ws.readWorkspaceFile({ path: "file-1048576" })).content.length],
  ];
  for (const [label, run] of cases) {
    const times: number[] = [];
    let bytes = 0;
    c.collector.start(c.ui.input());
    for (let i = 0; i < 5; i++) {
      const t0 = performance.now();
      bytes = await run();
      times.push(performance.now() - t0);
      await sleep(150);
    }
    const m = c.collector.stop();
    runs.push({ label, bytes, medianMs: Math.round(times.sort((a, b) => a - b)[2]!), maxMs: Math.round(Math.max(...times)), ...m });
  }
  // Reference only: what a UI that JSON.parsed the 20 MB blob on the main thread would pay.
  const big = (await tr.transcriptItem({ sessionId: "s", itemId: "blob-20" })).item!.contentJson;
  const t0 = performance.now();
  JSON.parse(new TextDecoder().decode(big));
  return { runs, referenceMainThreadJsonParse20MBMs: Math.round(performance.now() - t0) };
}

export async function s4(c: Ctx) {
  const rate = num(c, "rate", 4) * 1048576;
  const host = createClient(HostService, c.transport);
  let got = 0, n = 0;
  c.collector.start(c.ui.input());
  const t0 = performance.now();
  for await (const r of host.subscribe({ topic: `flood?bytes=${num(c, "mb", 50) << 20}&chunk=32768` })) {
    if (r.kind.case !== "event") continue;
    got += r.kind.value.payload.length;
    n++;
    await sleep((r.kind.value.payload.length / rate) * 1000 || 0); // deliberately slow consumer
  }
  const m = c.collector.stop();
  return { consumerRateMiBs: rate / 1048576, receivedBytes: got, messages: n, durationMs: Math.round(performance.now() - t0), ...m };
}

export async function s5(c: Ctx) {
  const host = createClient(HostService, c.transport);
  const total = num(c, "total", 20000);
  const topic = `seq?total=${total}&rate=3000`;
  const seen: bigint[] = [];
  let cursor: { topic: string; incarnationId: string; sequence: bigint } | undefined;
  let reconnects = 0, dup = 0, gaps = 0, snapshots = 0;
  for (let attempt = 0; attempt < 30; attempt++) {
    try {
      for await (const r of host.subscribe({ topic, cursor })) {
        if (r.kind.case === "snapshot") {
          snapshots++;
          cursor = { topic, incarnationId: r.kind.value.incarnationId, sequence: r.kind.value.sequence };
        } else if (r.kind.case === "event") {
          const s = r.kind.value.sequence;
          const last = seen.at(-1) ?? 0n;
          if (s <= last) dup++;
          else if (s !== last + 1n) gaps++;
          seen.push(s);
          cursor = { topic, incarnationId: "spike-inc", sequence: s };
        }
      }
      break;
    } catch {
      reconnects++;
      await sleep(300);
    }
  }
  return { expected: total, received: seen.length, reconnects, duplicates: dup, gaps, snapshots, ok: seen.length === total && !dup && !gaps && reconnects >= 1 };
}

export async function s0(c: Ctx) {
  const sizes = [1024, 65536, 1 << 20, 8 << 20];
  const out: Record<string, unknown>[] = [];
  if (c.variant === "B") {
    out.push(...(await c.workerLink!.runS0(sizes, await c.getPort("s0"))));
  } else {
    // A path: renderer -> main -> renderer through ipcRenderer.
    for (const size of sizes) {
      const count = Math.max(8, Math.min(5000, Math.floor((128 << 20) / size)));
      const buf = new Uint8Array(size);
      let t0 = performance.now();
      for (let i = 0; i < count; i++) await c.fugue.s0.echo(buf);
      let s = (performance.now() - t0) / 1000;
      out.push({ path: "ipc invoke echo (round trip, renderer-main-renderer)", size, count, msgPerSec: Math.round(count / s), MBps: Math.round((count * size) / 1048576 / s) });
      let got = 0;
      const done = new Promise<void>((r) => c.fugue.s0.onChunk(() => ++got === count && r()));
      t0 = performance.now();
      await c.fugue.s0.push(size, count);
      await done;
      s = (performance.now() - t0) / 1000;
      out.push({ path: "webContents.send main->renderer (one way)", size, count, msgPerSec: Math.round(count / s), MBps: Math.round((count * size) / 1048576 / s) });
    }
  }
  return { runs: out };
}

export const SCENARIOS: Record<string, (c: Ctx) => Promise<unknown>> = { S0: s0, S1: s1, S2: s2, S3: s3, S4: s4, S5: s5 };

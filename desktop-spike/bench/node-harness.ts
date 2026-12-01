// Node-only harness: measures the proxy halves (A: connect-node + structured
// clone hop; B: raw h2c relay + credit) against fakehost WITHOUT Electron.
// It is not a substitute for the Electron run (no renderer, no real IPC).
import { fork, spawn, type ChildProcess } from "node:child_process";
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { monitorEventLoopDelay } from "node:perf_hooks";
import path from "node:path";
import { create, fromBinary, toBinary, type Message } from "@bufbuild/protobuf";
import { SubscribeRequestSchema, SubscribeResponseSchema, type SubscribeResponse } from "../src/gen/fugue/host/v1/event_pb";
import { TranscriptDeltaSchema, TranscriptSnapshotSchema, TranscriptItemRequestSchema, TranscriptItemResponseSchema } from "../src/gen/fugue/transcript/v1/transcript_pb";
import { ReadWorkspaceFileRequestSchema, ReadWorkspaceFileResponseSchema } from "../src/gen/fugue/workspace/v1/workspace_pb";
import { PortClient } from "../src/shared/portclient";
import type { PortRes } from "../src/shared/protocol";

const arg = (k: string, d: string) => process.argv.find((a) => a.startsWith(`--${k}=`))?.split("=")[1] ?? d;
const variant = arg("variant", "B") as "A" | "B";
const scenario = arg("scenario", "S1");
const root = process.cwd();
const sock = `/tmp/fugue-spike-${process.pid}.sock`;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const pct = (a: number[], p: number) => (a.length ? [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor((p / 100) * a.length))]! : NaN);
const rssKb = (pid: number) => Number(/VmRSS:\s+(\d+)/.exec(readFileSync(`/proc/${pid}/status`, "utf8"))?.[1] ?? 0);
const cpuTicks = (pid: number) => { const f = readFileSync(`/proc/${pid}/stat`, "utf8").split(") ")[1]!.split(" "); return Number(f[11]) + Number(f[12]); };

let fake: ChildProcess;
function startFake(extra: string[] = []) {
  fake = spawn(path.join(root, "bin-fakehost"), ["--socket", sock, ...extra], { stdio: "ignore" });
  return fake;
}

// ---- connection abstraction --------------------------------------------
interface Conn {
  child: ChildProcess;
  unary(p: string, body: Uint8Array): Promise<Uint8Array | Message>;
  subscribe(topic: string, cursor: { seq: bigint; inc: string } | undefined, onResp: (r: SubscribeResponse, wire: number) => Promise<void> | void, signal?: AbortSignal): Promise<void>;
  stats(): Promise<Record<string, number>>;
}
function connect(): Conn {
  const child = fork(path.join(root, "dist/bench-proxy-child.js"), { env: { ...process.env, VARIANT: variant, SOCKET: sock }, serialization: "advanced", execPath: process.execPath.includes("bun") ? "node" : process.execPath });
  const subReq = (topic: string, cursor?: { seq: bigint; inc: string }) =>
    toBinary(SubscribeRequestSchema, create(SubscribeRequestSchema, { topic, cursor: cursor ? { topic, incarnationId: cursor.inc, sequence: cursor.seq } : undefined }));
  const SUB = "/fugue.host.v1.HostService/Subscribe";
  if (variant === "B") {
    const pc = new PortClient((m) => child.send(m));
    let statsWaiter: ((s: Record<string, number>) => void) | null = null;
    child.on("message", (m: PortRes) => (m.t === "stats" ? statsWaiter?.(m.stats as unknown as Record<string, number>) : pc.handle(m)));
    return {
      child,
      unary: (p, body) => pc.unary(p, body),
      async subscribe(topic, cursor, onResp, signal) {
        for await (const { data, wire } of pc.stream(SUB, subReq(topic, cursor), signal)) await onResp(fromBinary(SubscribeResponseSchema, data), wire);
      },
      stats: () => new Promise((r) => { statsWaiter = r; child.send({ t: "stats" }); }),
    };
  }
  // A: the child pushes decoded messages as fast as it gets them. The queue
  // below stands in for the renderer-side IPC queue (no flow control in A).
  let rid = 1;
  const handlers = new Map<number, (m: any) => void>();
  let statsWaiter: ((s: Record<string, number>) => void) | null = null;
  child.on("message", (m: any) => (m.t === "stats" ? statsWaiter?.(m.stats) : handlers.get(m.rid)?.(m)));
  return {
    child,
    unary: (p, body) => new Promise((resolve, reject) => {
      const id = rid++;
      handlers.set(id, (m) => (m.t === "unary" ? resolve(m.message) : reject(new Error(m.message))));
      child.send({ t: "unary", rid: id, path: p, bytes: body });
    }),
    subscribe: (topic, cursor, onResp, signal) => new Promise<void>((resolve, reject) => {
      const id = rid++;
      const q: SubscribeResponse[] = [];
      let ended: Error | null | undefined;
      let pumping = false;
      const pump = async () => {
        if (pumping) return;
        pumping = true;
        while (q.length) await onResp(q.shift()!, 0);
        pumping = false;
        if (ended !== undefined) ended ? reject(ended) : resolve();
      };
      handlers.set(id, (m) => {
        if (m.t === "msg") { q.push(m.message); void pump(); }
        else { ended = m.t === "err" ? new Error(m.message) : null; void pump(); }
      });
      signal?.addEventListener("abort", () => child.send({ t: "cancel", rid: id }));
      child.send({ t: "stream", rid: id, path: SUB, bytes: subReq(topic, cursor) });
    }),
    stats: () => new Promise((r) => { statsWaiter = r; child.send({ t: "stats" }); }),
  };
}

// ---- sampling -----------------------------------------------------------
function sampler(pids: Record<string, number>) {
  const series: { t: number; [k: string]: number }[] = [];
  const t0 = performance.now();
  const c0 = Object.fromEntries(Object.entries(pids).map(([k, p]) => [k, cpuTicks(p)]));
  const iv = setInterval(() => series.push({ t: Math.round(performance.now() - t0), ...Object.fromEntries(Object.entries(pids).map(([k, p]) => [k, Math.round(rssKb(p) / 1024)])) }), 200);
  return () => {
    clearInterval(iv);
    const wall = (performance.now() - t0) / 1000;
    const cpu = Object.fromEntries(Object.entries(pids).map(([k, p]) => [`${k}CpuPct`, Math.round(((cpuTicks(p) - c0[k]!) / 100 / wall) * 1000) / 10]));
    const rss: Record<string, number> = {};
    for (const k of Object.keys(pids)) {
      const v = series.map((s) => s[k]!);
      Object.assign(rss, { [`${k}RssStartMiB`]: v[0], [`${k}RssMaxMiB`]: Math.max(...v), [`${k}RssEndMiB`]: v.at(-1) });
    }
    return { ...cpu, ...rss, rssSeries: series.filter((_, i) => i % 5 === 0) };
  };
}

const stampOf = (title: string) => (title.startsWith("ts:") ? Number(title.slice(3)) : NaN);

async function main() {
  startFake();
  await sleep(300);
  const conn = connect();
  await new Promise((r) => conn.child.once("message", r)); // ready
  const loop = monitorEventLoopDelay({ resolution: 5 });
  loop.enable();
  const out: Record<string, unknown> = { variant, flushMode: process.env.FLUSH_MODE ?? "trailing16ms", scenario, harness: "node-only (no Electron)" };
  const stop = sampler({ proxy: conn.child.pid!, harness: process.pid });
  const T = "/fugue.transcript.v1.TranscriptService/TranscriptItem";
  const F = "/fugue.workspace.v1.WorkspaceService/ReadWorkspaceFile";

  if (scenario === "S1") {
    const runs: Record<string, unknown>[] = [];
    for (const items of [2000, 10000]) {
      const t0 = performance.now();
      let tFirst = 0, bytes = 0, decodeMs = 0, n = 0;
      const ac = new AbortController();
      await conn.subscribe(`transcript:s?items=${items}`, undefined, (r, wire) => {
        if (r.kind.case !== "snapshot") return;
        tFirst = performance.now() - t0;
        bytes = r.kind.value.state.length;
        const d0 = performance.now();
        n = fromBinary(TranscriptSnapshotSchema, r.kind.value.state).items.length;
        decodeMs = performance.now() - d0;
        ac.abort();
      }, ac.signal).catch(() => {});
      runs.push({ items, snapshotBytes: bytes, decodedItems: n, subscribeToSnapshotReceivedMs: Math.round(tFirst), consumerDecodeMs: Math.round(decodeMs) });
    }
    out.runs = runs;
  } else if (scenario === "S2") {
    const lat: number[] = [];
    const ac = new AbortController();
    let evs = 0;
    const subs = Array.from({ length: 6 }, (_, i) => conn.subscribe(`transcript:s${i}?items=200&cps=3000&evps=2&dur=12`, undefined, (r) => {
      if (r.kind.case !== "event") return;
      evs++;
      const ev = r.kind.value;
      if (ev.type === "transcript.delta") lat.push(Date.now() - stampOf(fromBinary(TranscriptDeltaSchema, ev.payload).view!.title));
    }, ac.signal).catch(() => {}));
    await Promise.all(subs);
    out.events = evs; out.hostToRecvP50Ms = pct(lat, 50); out.hostToRecvP95Ms = pct(lat, 95); out.hostToRecvMaxMs = Math.max(...lat);
  } else if (scenario === "S3") {
    const runs: Record<string, unknown>[] = [];
    for (const [label, p, body] of [
      ["content_json 1MB", T, toBinary(TranscriptItemRequestSchema, create(TranscriptItemRequestSchema, { itemId: "blob-1" }))],
      ["content_json 5MB", T, toBinary(TranscriptItemRequestSchema, create(TranscriptItemRequestSchema, { itemId: "blob-5" }))],
      ["content_json 20MB", T, toBinary(TranscriptItemRequestSchema, create(TranscriptItemRequestSchema, { itemId: "blob-20" }))],
      ["file 1MiB", F, toBinary(ReadWorkspaceFileRequestSchema, create(ReadWorkspaceFileRequestSchema, { path: "file-1048576" }))],
    ] as const) {
      const times: number[] = [];
      let size = 0;
      for (let i = 0; i < 5; i++) {
        const t0 = performance.now();
        const r = await conn.unary(p, body);
        let m: any = r;
        if (r instanceof Uint8Array) m = fromBinary(p === T ? TranscriptItemResponseSchema : ReadWorkspaceFileResponseSchema, r);
        size = (m.item?.contentJson ?? m.content).length;
        times.push(performance.now() - t0);
      }
      runs.push({ label, bytes: size, medianMs: Math.round(pct(times, 50)), maxMs: Math.round(Math.max(...times)) });
    }
    out.runs = runs;
  } else if (scenario === "S4") {
    const total = Number(arg("mb", "50")) << 20, rateMiBs = Number(arg("rate", "4"));
    let got = 0, maxStatsBuffered = 0, n = 0;
    const t0 = performance.now();
    const sIv = setInterval(async () => { const s = await conn.stats(); maxStatsBuffered = Math.max(maxStatsBuffered, s.bufferedBytesMax ?? 0); }, 500);
    await conn.subscribe(`flood?bytes=${total}&chunk=32768`, undefined, async (r) => {
      if (r.kind.case !== "event") return;
      got += r.kind.value.payload.length;
      n++;
      await sleep((r.kind.value.payload.length / (rateMiBs * 1048576)) * 1000); // deliberately slow consumer
    });
    clearInterval(sIv);
    out.rateMiBs = rateMiBs; out.receivedBytes = got; out.totalBytes = total; out.messages = n; out.durationMs = Math.round(performance.now() - t0);
    out.proxyBufferedBytesMax = variant === "B" ? maxStatsBuffered : "not accounted in A (no queue accounting; see RSS)";
  } else if (scenario === "S5") {
    const totalEv = 20000;
    const seen: bigint[] = [];
    let cursor: { seq: bigint; inc: string } | undefined;
    let reconnects = 0, dup = 0, gaps = 0, snapshots = 0;
    fake.kill();
    await sleep(200);
    startFake(["--crash-after", "6000"]);
    fake.on("exit", () => { setTimeout(() => startFake(), 400); });
    await sleep(300);
    for (let attempt = 0; attempt < 20; attempt++) {
      try {
        await conn.subscribe(`seq?total=${totalEv}&rate=3000`, cursor, (r) => {
          if (r.kind.case === "snapshot") { snapshots++; cursor = { seq: r.kind.value.sequence, inc: r.kind.value.incarnationId }; }
          else if (r.kind.case === "event") {
            const s = r.kind.value.sequence;
            const last = seen.at(-1) ?? 0n;
            if (s <= last) dup++; else if (s !== last + 1n) gaps++;
            seen.push(s);
            cursor = { seq: s, inc: "spike-inc" };
          }
        });
        break;
      } catch { reconnects++; await sleep(300); }
    }
    out.expected = totalEv; out.received = seen.length; out.reconnects = reconnects; out.duplicates = dup; out.gaps = gaps; out.snapshots = snapshots;
    out.ok = seen.length === totalEv && dup === 0 && gaps === 0 && reconnects >= 1;
  }
  const s = await conn.stats();
  Object.assign(out, { proxyLoopDelayP99Ms: Math.round(s.loopDelayP99Ms! * 100) / 100, proxyLoopDelayMaxMs: Math.round(s.loopDelayMaxMs! * 100) / 100, harnessLoopDelayP99Ms: Math.round(loop.percentile(99) / 1e4) / 100, harnessLoopDelayMaxMs: Math.round(loop.max / 1e4) / 100 });
  if (variant === "B") Object.assign(out, { proxyStats: s });
  Object.assign(out, stop());
  mkdirSync(path.join(root, "results"), { recursive: true });
  writeFileSync(path.join(root, `results/node-${variant}${process.env.FLUSH_MODE === "leading" ? "lead" : ""}-${scenario}${arg("tag", "")}.json`), JSON.stringify(out, null, 1));
  console.log(JSON.stringify({ ...out, rssSeries: undefined }));
  conn.child.kill();
  fake.removeAllListeners("exit");
  fake.kill();
  process.exit(0);
}
void main();

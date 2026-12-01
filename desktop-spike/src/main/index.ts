// Electron main process. In variant B it is only a broker: it forks the
// utility process, creates MessageChannelMain pairs and hands the ends out.
// It is never on the data path. In variant A it is the proxy (ProxyA).
import { monitorEventLoopDelay } from "node:perf_hooks";
import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { app, BrowserWindow, ipcMain, MessageChannelMain, net, protocol, session, utilityProcess, type IpcMainEvent, type IpcMainInvokeEvent } from "electron";
import { Code, ConnectError } from "@connectrpc/connect";
import { ProxyA } from "./proxyA";

const arg = (k: string, d = "") => process.argv.find((a) => a.startsWith(`--${k}=`))?.slice(k.length + 3) ?? d;
const variant = arg("variant", "B") as "A" | "B";
const scenario = arg("scenario", "S1");
const socketPath = arg("socket");
const outFile = arg("out");
const params: Record<string, string> = {};
for (const a of process.argv) if (a.startsWith("--p.")) params[a.slice(4, a.indexOf("="))] = a.slice(a.indexOf("=") + 1);

const distDir = path.join(app.getAppPath(), "dist");
const rendererDir = path.join(distDir, "renderer");
const CSP = "default-src 'none'; script-src 'self'; worker-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'none'; frame-ancestors 'none'";

protocol.registerSchemesAsPrivileged([{ scheme: "app", privileges: { standard: true, secure: true, supportFetchAPI: true } }]);

let win: BrowserWindow;
let utility: Electron.UtilityProcess | null = null;
let utilityStats: { stats?: unknown; rss?: number } = {};
const proxyA = variant === "A" ? new ProxyA(socketPath) : null;
const streams = new Map<number, AbortController>();

// The renderer's top frame of our own window is the only valid sender.
function trusted(e: IpcMainEvent | IpcMainInvokeEvent): boolean {
  const f = e.senderFrame;
  return !!f && f === win.webContents.mainFrame && f.url.startsWith("app://app/");
}

const errOf = (e: unknown) => {
  const ce = ConnectError.from(e);
  return { code: ce.code as number, message: ce.rawMessage };
};

function wireA(): void {
  ipcMain.handle("rpc:unary", async (e, p: unknown, body: unknown) => {
    if (!trusted(e) || !(body instanceof Uint8Array)) return { error: { code: Code.PermissionDenied, message: "untrusted sender" } };
    try {
      return { message: await proxyA!.unary(p as string, body) };
    } catch (err) {
      return { error: errOf(err) };
    }
  });
  ipcMain.on("rpc:stream", (e, id: number, p: unknown, body: unknown) => {
    if (!trusted(e) || !Number.isInteger(id) || !(body instanceof Uint8Array) || streams.has(id)) return;
    const ac = new AbortController();
    streams.set(id, ac);
    const send = (ev: unknown) => !e.sender.isDestroyed() && e.sender.send("rpc:ev", id, ev);
    proxyA!.stream(p as string, body, (msg) => send({ msg }), ac.signal).then(
      () => send({ end: true }),
      (err) => send({ error: errOf(err) }),
    ).finally(() => streams.delete(id));
  });
  ipcMain.on("rpc:cancel", (e, id: number) => {
    if (trusted(e)) streams.get(id)?.abort();
  });
}

function wireB(): void {
  utility = utilityProcess.fork(path.join(distDir, "utility", "main.js"), [], {
    serviceName: "fugue-host-proxy",
    env: { FUGUE_SPIKE_SOCKET: socketPath, FUGUE_SPIKE_BENCH: "1", FLUSH_MODE: process.env.FLUSH_MODE ?? "" },
  });
  utility.on("message", (m) => {
    if ((m as { t?: string }).t === "stats") utilityStats = m as typeof utilityStats;
  });
  // One port pair per request, only for our top frame. Re-attaching in the
  // utility revokes the previous port (see ProxyCore.attach).
  ipcMain.on("rpc-port:request", (e, purpose: unknown) => {
    if (!trusted(e) || (purpose !== "rpc" && purpose !== "s0")) return;
    const { port1, port2 } = new MessageChannelMain();
    utility!.postMessage({ t: purpose === "rpc" ? "attach" : "attach-s0" }, [port1]);
    e.sender.postMessage("rpc-port", purpose, [port2]);
  });
}

function wireS0(): void {
  ipcMain.handle("s0:echo", (e, b: Uint8Array) => (trusted(e) ? b : undefined));
  ipcMain.handle("s0:push", (e, size: number, count: number) => {
    if (!trusted(e)) return;
    const buf = new Uint8Array(size);
    for (let i = 0; i < count; i++) e.sender.send("s0:chunk", buf);
  });
}

// ---- metrics -------------------------------------------------------------
const loop = monitorEventLoopDelay({ resolution: 5 });
const samples: { t: number; totalMiB: number; byType: Record<string, number>; cpu: Record<string, number> }[] = [];
function sample(t0: number): void {
  const byType: Record<string, number> = {};
  const cpu: Record<string, number> = {};
  let total = 0;
  for (const m of app.getAppMetrics()) {
    byType[m.type] = (byType[m.type] ?? 0) + m.memory.workingSetSize / 1024;
    cpu[m.type] = (cpu[m.type] ?? 0) + m.cpu.percentCPUUsage;
    total += m.memory.workingSetSize / 1024;
  }
  samples.push({ t: Date.now() - t0, totalMiB: Math.round(total), byType: Object.fromEntries(Object.entries(byType).map(([k, v]) => [k, Math.round(v)])), cpu });
}

function summarize(t0: number) {
  const types = new Set(samples.flatMap((s) => Object.keys(s.byType)));
  const perType: Record<string, unknown> = {};
  for (const ty of types) {
    const mem = samples.map((s) => s.byType[ty] ?? 0);
    const cpu = samples.map((s) => s.cpu[ty] ?? 0);
    perType[ty] = { startMiB: mem[0], maxMiB: Math.max(...mem), endMiB: mem.at(-1), avgCpuPct: Math.round((cpu.reduce((a, b) => a + b, 0) / cpu.length) * 10) / 10 };
  }
  const tot = samples.map((s) => s.totalMiB);
  return {
    mainLoopDelayMs: { p50: loop.percentile(50) / 1e6, p99: loop.percentile(99) / 1e6, max: loop.max / 1e6 },
    totalWorkingSetMiB: { start: tot[0], max: Math.max(...tot), end: tot.at(-1) },
    perType,
    wallSeconds: (Date.now() - t0) / 1000,
    memorySeries: samples.filter((_, i) => i % 4 === 0),
  };
}

app.whenReady().then(async () => {
  protocol.handle("app", (req) => {
    const u = new URL(req.url);
    const file = path.normalize(path.join(rendererDir, u.pathname === "/" ? "index.html" : u.pathname));
    if (!file.startsWith(rendererDir + path.sep)) return new Response("forbidden", { status: 403 });
    return net.fetch("file://" + file).then((r) => {
      const h = new Headers(r.headers);
      h.set("Content-Security-Policy", CSP);
      if (file.endsWith(".js")) h.set("Content-Type", "text/javascript");
      return new Response(r.body, { status: r.status, headers: h });
    });
  });
  session.defaultSession.setPermissionRequestHandler((_wc, _p, cb) => cb(false));

  win = new BrowserWindow({
    width: 1280,
    height: 820,
    show: true,
    webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false, preload: path.join(distDir, "preload.js"), backgroundThrottling: false },
  });
  win.webContents.setWindowOpenHandler(() => ({ action: "deny" }));
  win.webContents.on("will-navigate", (e) => e.preventDefault());

  ipcMain.on("bench:config", (e) => {
    e.returnValue = trusted(e) ? { variant, scenario, params } : null;
  });
  if (variant === "A") wireA();
  else wireB();
  wireS0();

  let t0 = Date.now();
  loop.enable();
  const iv = setInterval(() => sample(t0), 250);
  let idle: unknown = null;
  // The renderer waits here: 2.5 s of idle app is recorded as the baseline,
  // then the histogram and series restart for the scenario proper.
  ipcMain.handle("bench:start", async (e) => {
    if (!trusted(e)) return;
    await new Promise((r) => setTimeout(r, 2500));
    idle = summarize(t0);
    delete (idle as { memorySeries?: unknown }).memorySeries;
    loop.reset();
    samples.length = 0;
    t0 = Date.now();
  });
  const hard = setTimeout(() => finish({ error: "timeout" }), Number(params.timeoutMs ?? 180000));

  const finish = async (result: unknown) => {
    clearInterval(iv);
    clearTimeout(hard);
    sample(t0);
    if (utility) {
      utility.postMessage({ t: "stats" });
      await new Promise((r) => setTimeout(r, 300));
    }
    const out = { variant, flushMode: process.env.FLUSH_MODE || "trailing16ms", scenario, params, electron: process.versions.electron, chrome: process.versions.chrome, node: process.versions.node, result, idleBaseline: idle, main: summarize(t0), utility: utilityStats };
    if (outFile) {
      mkdirSync(path.dirname(outFile), { recursive: true });
      writeFileSync(outFile, JSON.stringify(out, null, 1));
    }
    app.exit(0);
  };
  ipcMain.handle("bench:report", (e, json: string) => {
    if (!trusted(e)) return;
    void finish(JSON.parse(json));
  });
  win.webContents.on("render-process-gone", (_e, d) => void finish({ error: `renderer gone: ${d.reason}` }));
  await win.loadURL("app://app/index.html");
});

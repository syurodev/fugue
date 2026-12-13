import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { RENDERER_DIR, startRendererServer } from "./rendererServer";

// FUG-292 (D1e): scrolling 50,000 rows by 30 columns stays smooth.
//
// How it is measured: the table is loaded to the host's cap first (the loading is not what is measured). Then a Chromium trace
// (`devtools.timeline` plus the `RunTask` events of `disabled-by-default-devtools.timeline`) is recorded, one trace per stretch, while the
// grid scrolls five stretches of the table, 150 animation frames of 600 px each, with its columns moving too. The jump to a stretch (a
// scrollbar drag, which mounts a whole window of rows at once) happens before its trace starts. The trace is read for `RunTask` events on the
// page's renderer main thread (CrRendererMain). A task is "long" over 50 ms, the line the Long Tasks API draws. The run fails on any such
// task, and checks the JS heap against the 1 GB budget. Tracing itself slows the page, so the figure is a ceiling.

test.describe.configure({ timeout: 180_000 });

let server: { url: string; close: () => Promise<void> };
test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  server = await startRendererServer();
});
test.afterAll(async () => {
  await server?.close();
});

function readTrace(file: string): TraceEvent[] {
  const parsed = JSON.parse(fs.readFileSync(file, "utf8")) as { traceEvents: TraceEvent[] } | TraceEvent[];
  return Array.isArray(parsed) ? parsed : parsed.traceEvents;
}

interface TraceEvent {
  name?: string;
  ph?: string;
  dur?: number;
  ts?: number;
  pid?: number;
  tid?: number;
  args?: { name?: string };
}

// A task over 50 ms is the page's own only on a quiet machine: with CI set, or with the load average above half the cores, another process
// decides the figure and the run says so instead of passing or failing on it. FUGUE_PERF_FORCE=1 runs it anyway (pin it to idle cores with
// taskset). CI does not run this spec as a gate.
const busy = Boolean(process.env.CI) || (!process.env.FUGUE_PERF_FORCE && (os.loadavg()[0] ?? 0) > os.cpus().length / 2);

test("scrolling 50,000 rows by 30 columns has no long task over 50 ms", async ({ browser }, info) => {
  test.skip(busy, "the machine is loaded, so a long task would not be this page's");
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
  const page = await context.newPage();
  await page.goto(`${server.url}/?database-preview=1&scene=list&theme=light`, { waitUntil: "networkidle" });
  await page.locator('[data-part="db-row"]', { hasText: "Orders (RDS)" }).first().click();
  await page.locator('[data-part="db-row"][data-kind="database"]').click();
  await page.locator('[data-row-key="s:db-orders:orders:public"]').click();
  await page.locator('[data-row-key="f:s:db-orders:orders:public:table"]').click();
  await page
    .locator('[data-part="db-row"][data-kind="object"]', { hasText: /^order_items$/ })
    .first()
    .click();
  const grid = page.locator('[role="grid"][data-part="grid-scroll"]:visible');
  await expect(grid).toBeVisible();
  await expect
    .poll(
      async () => {
        await grid.evaluate((el) => {
          el.scrollTop = el.scrollHeight;
        });
        return page.locator('[data-part="row-cap"]').count();
      },
      { timeout: 90_000, intervals: [100] },
    )
    .toBe(1);
  const total = await grid.evaluate((el) => el.scrollHeight - el.clientHeight);
  const stretchFrames = 150;
  const categories = ["devtools.timeline", "disabled-by-default-devtools.timeline", "toplevel"];
  let steps = 0;
  let tasks = 0;
  let worst = 0;
  // Five stretches of the table: the top, each quarter and the end. Jumping to a stretch is a scrollbar drag, which mounts a whole new
  // window of rows at once; it is done before the trace starts and is not part of the scroll measured.
  for (const [k, at] of [0, 0.25, 0.5, 0.75, 1].entries()) {
    await grid.evaluate(
      (el, top) => {
        el.scrollTop = top;
      },
      Math.max(0, Math.floor(total * at) - (at === 1 ? stretchFrames * 600 : 0)),
    );
    await page.waitForTimeout(500);
    const tracePath = info.outputPath(`scroll-trace-${k}.json`);
    await browser.startTracing(page, { path: tracePath, categories });
    steps += await grid.evaluate(
      (el, frames) =>
        new Promise<number>((resolve) => {
          const win = globalThis as unknown as { requestAnimationFrame(cb: () => void): number };
          const max = el.scrollHeight - el.clientHeight;
          // A fast trackpad fling is a few hundred pixels a frame: 600 px is about 21 rows. The columns move too, so both virtualizers work.
          let n = 0;
          const tick = () => {
            n++;
            el.scrollTop = Math.min(max, el.scrollTop + 600);
            if (n % 4 === 0) el.scrollLeft = (el.scrollLeft + 300) % Math.max(1, el.scrollWidth - el.clientWidth);
            if (n >= frames) resolve(n);
            else win.requestAnimationFrame(tick);
          };
          win.requestAnimationFrame(tick);
        }),
      stretchFrames,
    );
    await browser.stopTracing();
    const events = readTrace(tracePath);
    // The page's renderer main thread: the thread named CrRendererMain that ran the most tasks.
    const mains = events.filter((e) => e.name === "thread_name" && e.args?.name === "CrRendererMain");
    const perThread = new Map<string, TraceEvent[]>();
    for (const t of events.filter((e) => e.name === "RunTask" && e.ph === "X" && typeof e.dur === "number")) {
      if (!mains.some((m) => m.pid === t.pid && m.tid === t.tid)) continue;
      const key = `${t.pid}:${t.tid}`;
      perThread.set(key, [...(perThread.get(key) ?? []), t]);
    }
    const main = [...perThread.values()].sort((a, b) => b.length - a.length)[0] ?? [];
    tasks += main.length;
    worst = Math.max(worst, ...main.map((t) => (t.dur ?? 0) / 1000));
  }
  const heap = await page.evaluate(
    () => (globalThis as unknown as { performance: { memory?: { usedJSHeapSize: number } } }).performance.memory?.usedJSHeapSize ?? 0,
  );
  await context.close();

  info.annotations.push({
    type: "perf",
    description: `${steps} scroll steps, ${tasks} tasks, longest ${worst.toFixed(1)} ms, JS heap ${(heap / 1048576).toFixed(0)} MiB`,
  });
  console.log(`scroll steps ${steps}, main-thread tasks ${tasks}, longest task ${worst.toFixed(1)} ms, JS heap ${(heap / 1048576).toFixed(0)} MiB`);
  expect(steps).toBe(5 * stretchFrames);
  expect(worst).toBeLessThanOrEqual(50);
  expect(heap).toBeLessThan(1024 * 1048576);
});

import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { RENDERER_DIR, startRendererServer } from "./rendererServer";

// Performance check (desktop-shell §7): a 5,000 item transcript (25 pages) with a stream into the last item.
// Numbers are printed, and bounded loosely so a regression of an order of magnitude fails.

type Store = { getState(): { transcripts: Record<string, { items: { streaming?: { text: string } }[]; hasMore: boolean }> } };
type Preview = { host: { data: { store: Store }; streamInto(s: string, i: string, t: string): void } };

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

function pssKb(pid: number): number {
  const rollup = fs.readFileSync(`/proc/${pid}/smaps_rollup`, "utf8");
  return Number(/^Pss:\s+(\d+) kB/m.exec(rollup)?.[1] ?? 0);
}

test("5,000 items load in 25 pages and a stream into the last item keeps frames short", async ({ page, browser }) => {
  test.setTimeout(120_000);
  await page.goto(`${server.url}/?session-preview=stress&theme=light`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();

  // Walk to the top until every page is read, the way a user scrolling up would trigger them.
  const viewport = page.locator('[data-part="virtual-list-viewport"]');
  const loadStart = Date.now();
  await expect
    .poll(
      async () => {
        await viewport.evaluate((el) => {
          el.scrollTop = 0;
        });
        return page.evaluate(
          () => (globalThis as unknown as { __fuguePreview: Preview }).__fuguePreview.host.data.store.getState().transcripts.s1?.items.length ?? 0,
        );
      },
      { timeout: 60_000, intervals: [50] },
    )
    .toBe(5000);
  const loadMs = Date.now() - loadStart;

  // Stream into the last item for 4 s at 30 updates per second and record frame times.
  const frames = await page.evaluate(async () => {
    const g = globalThis as unknown as { __fuguePreview: Preview; requestAnimationFrame(cb: (t: number) => void): number; performance: { now(): number } };
    const times: number[] = [];
    let running = true;
    const tick = (t: number) => {
      times.push(t);
      if (running) g.requestAnimationFrame(tick);
    };
    g.requestAnimationFrame(tick);
    const lastId = "i5000";
    let text = "Streaming";
    const end = g.performance.now() + 4000;
    while (g.performance.now() < end) {
      text += " and the answer keeps growing with `code` and **bold** words";
      g.__fuguePreview.host.streamInto("s1", lastId, text);
      await new Promise((r) => setTimeout(r, 33));
    }
    running = false;
    return times;
  });
  const deltas = frames.slice(1).map((t, i) => t - (frames[i] ?? t));
  deltas.sort((a, b) => a - b);
  const pct = (p: number) => deltas[Math.min(deltas.length - 1, Math.floor(deltas.length * p))] ?? 0;

  const session = await browser.newBrowserCDPSession();
  const info = (await session.send("SystemInfo.getProcessInfo")) as { processInfo: { type: string; id: number }[] };
  const pids = info.processInfo.filter((p) => p.type === "renderer" || p.type === "worker").map((p) => p.id);
  const pss = pids.reduce((sum, pid) => sum + pssKb(pid), 0);

  const streamed = await page.evaluate(() => {
    const items = (globalThis as unknown as { __fuguePreview: Preview }).__fuguePreview.host.data.store.getState().transcripts.s1?.items ?? [];
    return items[items.length - 1]?.streaming?.text.length ?? 0;
  });
  expect(streamed).toBeGreaterThan(1000);
  const rows = await page.locator('[data-part="virtual-list-inner"] > div > div').count();
  console.log(
    JSON.stringify({
      items: 5000,
      loadMs,
      domRows: rows,
      frames: deltas.length,
      frameMs: { p50: pct(0.5), p95: pct(0.95), p99: pct(0.99), max: deltas[deltas.length - 1] },
      rendererPssMiB: Math.round(pss / 1024),
    }),
  );
  expect(rows).toBeLessThan(80);
  expect(pct(0.95)).toBeLessThan(100);
  expect(pss / 1024).toBeLessThan(1024);
});

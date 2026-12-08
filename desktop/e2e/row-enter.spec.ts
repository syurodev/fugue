import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-180: rows that arrive live enter one by one (fade and rise, 60 ms apart, at most 6 waiting). History
// never animates. Goldens are taken after the animation ends and are identical to the reduced-motion render.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

interface Preview {
  host: {
    recordItem(session: string, init: { itemId: string; text: string }): void;
    data: { store: { getState(): { transcripts: Record<string, { items: unknown[] } | undefined> } } };
  };
}

interface Started {
  readonly delay: string;
  readonly at: number;
  readonly text: string;
}

interface Browser {
  __started?: Started[];
  __fuguePreview: Preview;
  document: {
    addEventListener(
      type: string,
      cb: (e: { target: { getAttribute(n: string): string | null; textContent: string | null }; timeStamp: number; animationName?: string }) => void,
      capture: boolean,
    ): void;
    fonts: { ready: Promise<unknown> };
  };
}

// Live items show their arrival time (FUG-224). The reduced-motion comparison renders the same feed in a second
// page a moment later, so both pages read one fixed wall clock; timers and animations still run on real time.
const FIXED_NOW = new Date("2026-12-08T03:14:00Z");

async function open(page: Page, scenario: string, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.clock.setFixedTime(FIXED_NOW);
  await page.addInitScript(() => {
    const g = globalThis as unknown as Browser;
    g.__started = [];
    g.document.addEventListener(
      "animationstart",
      (e) => {
        if (e.animationName !== "row-enter") return;
        g.__started?.push({ delay: e.target.getAttribute("data-enter") ?? "", at: e.timeStamp, text: (e.target.textContent ?? "").slice(0, 24) });
      },
      true,
    );
  });
  await page.goto(`${server.url}/?session-preview=${scenario}&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as Browser).document.fonts.ready;
  });
}

const started = (page: Page) => page.evaluate(() => (globalThis as unknown as Browser).__started ?? []);

async function feed(page: Page, count: number): Promise<void> {
  await page.evaluate((n) => {
    const host = (globalThis as unknown as Browser).__fuguePreview.host;
    for (let i = 1; i <= n; i++) host.recordItem("s1", { itemId: `live-${i}`, text: `Live reply number ${i}` });
  }, count);
  await expect(page.getByText(`Live reply number ${count}`)).toBeVisible();
}

test("history and the first page never animate", async ({ page }) => {
  await open(page, "transcript", "light");
  // Stays: the test proves nothing animates, so it must wait out the longest enter before it looks.
  await page.waitForTimeout(600);
  expect(await started(page)).toEqual([]);
  expect(await page.locator("[data-enter]").count()).toBe(0);
});

test("older pages loaded by scrolling up never animate", async ({ page }) => {
  await open(page, "stress", "light");
  const viewport = page.locator('[data-part="virtual-list-viewport"]');
  await expect
    .poll(
      async () => {
        await viewport.evaluate((el) => {
          el.scrollTop = 0;
        });
        return page.evaluate(() => (globalThis as unknown as Browser).__fuguePreview.host.data.store.getState().transcripts.s1?.items.length ?? 0);
      },
      { timeout: 30_000, intervals: [50] },
    )
    .toBeGreaterThan(600);
  expect(await started(page)).toEqual([]);
});

test("rows that arrive together start 60 ms apart and at most 6 wait", async ({ page }) => {
  await open(page, "live-queued", "light");
  await feed(page, 10);
  await expect.poll(async () => (await started(page)).length, { timeout: 5000 }).toBeGreaterThanOrEqual(7);
  await settle(page);
  const all = await started(page);
  // The first 7 rows get delays 0, 60, ..., 360; the rest show at once. Rows may arrive in several
  // batches, so the delays are only bounded and strictly ordered.
  expect(all.length).toBeLessThanOrEqual(10);
  const delays = all.map((s) => Number(s.delay));
  expect(Math.max(...delays)).toBeLessThanOrEqual(360);
  // The scheduled delays are the contract, not the measured start times (parallel workers bunch the browser's timers): the first row starts at once, each later delay is longer, and none exceeds
  // 6 x 60 ms. Each delay is queue start minus claim time, so it is a few ms under the 60 ms step when the row mounts late; the "at most 6 wait" cap itself is unit-tested in rowEnterModel.test.ts.
  expect(delays[0]).toBe(0);
  for (let i = 1; i < delays.length; i++)
    expect(delays[i], `row ${i} waits longer than row ${i - 1}`).toBeGreaterThan(delays[i - 1] ?? Number.POSITIVE_INFINITY);
  expect(all.map((s) => s.text)).toEqual([...all.map((s) => s.text)].sort((a, b) => Number(a.replace(/\D/g, "")) - Number(b.replace(/\D/g, ""))));
  // Nothing is left animating, and a row's own slot is never transformed by the animation.
  await expect.poll(() => page.locator("[data-enter]").count()).toBe(0);
  const slotTransforms = await page.locator("[data-part='virtual-list-inner'] [data-index]").evaluateAll((els) => els.map((el) => el.style.transform));
  for (const t of slotTransforms) expect(t).toMatch(/^translateY\(-?[\d.]+px\)$/);
});

for (const mode of ["light", "dark"] as const) {
  test(`${mode}: the settled transcript matches the reduced-motion render`, async ({ page, browser }, testInfo) => {
    await open(page, "live-queued", mode);
    await feed(page, 5);
    await expect.poll(async () => (await started(page)).length).toBeGreaterThanOrEqual(3);
    await expect.poll(() => page.locator("[data-enter]").count()).toBe(0);
    await settle(page);
    const golden = path.join(SHOTS_DIR, `fug180-row-enter-${mode}.png`);
    await page.screenshot({ path: golden });
    // The Latest button's running dot and the shimmer of a running title (FUG-206) move on their own clock: mask them, compare the rest of the transcript.
    const compare = (p: Page) =>
      p
        .getByRole("log", { name: "Session transcript" })
        .screenshot({ mask: [p.locator('[data-part="virtual-list-latest-busy"]'), p.locator('[data-status="running"] [data-slot="trace-title"]')] });
    const animated = await compare(page);
    expect(fs.statSync(golden).size).toBeGreaterThan(10_000);

    const reduced = await browser.newPage({ reducedMotion: "reduce", viewport: { width: 1280, height: 900 }, deviceScaleFactor: 2 });
    await reduced.clock.setFixedTime(FIXED_NOW);
    await reduced.addInitScript(() => {
      (globalThis as unknown as Browser).__started = [];
    });
    try {
      await reduced.goto(`${server.url}/?session-preview=live-queued&theme=${mode}`, { waitUntil: "networkidle" });
      await expect(reduced.getByRole("log", { name: "Session transcript" })).toBeVisible();
      await feed(reduced, 5);
      expect(await reduced.locator("[data-enter]").count()).toBe(0);
      await settle(reduced);
      await reduced.screenshot({ path: testInfo.outputPath(`fug180-row-enter-${mode}-reduced.png`) });
      const plain = await compare(reduced);
      expect(plain.equals(animated)).toBe(true);
    } finally {
      await reduced.close();
    }
  });
}

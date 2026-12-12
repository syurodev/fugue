import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-242: one compaction is one row: running with its elapsed time, then compacted with a formatted count, or not finished.

let server: { url: string; close: () => Promise<void> };

// 75 s after the running notice's first frame (10:00:00 + 100 s).
const FIXED_NOW = Date.parse("2026-12-01T10:02:55Z");

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

async function open(page: Page, mode: string): Promise<void> {
  await page.clock.setFixedTime(FIXED_NOW);
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?session-preview=compaction-states&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-242 ${mode}: running, compacted and failed compactions are each one row`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, mode);
    const rows = page.locator('[data-part="compacted-row"]');
    await expect(rows).toHaveCount(3);

    const done = rows.nth(0);
    await expect(done).toHaveAttribute("data-phase", "done");
    await expect(done).toContainText("Context compacted (467.3k tokens before)");

    const failed = rows.nth(1);
    await expect(failed).toHaveAttribute("data-phase", "failed");
    await expect(failed).toContainText("Compaction did not finish");

    const running = rows.nth(2);
    await expect(running).toHaveAttribute("data-phase", "running");
    await expect(running).toContainText("Compacting context…");
    await expect(running).toContainText("1m 15s");
    // The raw status word never shows as its own banner.
    await expect(page.getByText("compacting", { exact: true })).toHaveCount(0);

    await settle(page);
    const file = path.join(SHOTS_DIR, `fug242-compaction-states-${mode}.png`);
    await page.screenshot({ path: file });
    expect(fs.statSync(file).size).toBeGreaterThan(10_000);
    expect(errors).toEqual([]);
  });
}

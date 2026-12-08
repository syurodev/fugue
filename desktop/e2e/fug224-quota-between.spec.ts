import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-224: quota items in the middle of a turn never split the "Worked" group, and its time is the item wall time.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

async function open(page: Page, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1000, height: 640 });
  await page.goto(`${server.url}/?session-preview=quota-between&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-224 ${mode}: tool, quota, quota, tool is one Worked group with the real time`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, mode);

    const groups = page.locator('[data-part="work-group"]');
    await expect(groups).toHaveCount(1);
    await expect(groups.getByRole("button", { name: "Worked for 8s" })).toBeVisible();
    await expect(page.locator('[data-part="assistant-message"]')).toHaveCount(1);
    await groups.getByRole("button", { name: /^Worked for/ }).click();
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug224-quota-between-${mode}.png`) });
    expect(errors).toEqual([]);
  });
}

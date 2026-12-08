import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-179: a context compaction reads as a quiet row that opens to the summary, with golden shots in light and dark.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

async function open(page: Page, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?session-preview=compacted&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

const shot = async (page: Page, name: string) => {
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
};

for (const mode of ["light", "dark"] as const) {
  test(`FUG-179 ${mode}: a compaction is a quiet row, closed at first, and its summary opens as plain text`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, mode);
    const rows = page.locator('[data-part="compacted-row"]');
    await expect(rows).toHaveCount(2);
    const first = rows.nth(0);
    await expect(first).toContainText("Context compacted (27459 tokens before)");
    const trigger = first.getByRole("button");
    await expect(trigger).toHaveAttribute("aria-expanded", "false");
    await expect(first).not.toContainText("Primary Request and Intent");
    // A compaction whose summary has not arrived has nothing to open.
    await expect(rows.nth(1).getByRole("button")).toHaveCount(0);
    await shot(page, `fug179-compacted-closed-${mode}`);

    await trigger.click();
    await expect(first).toContainText("Primary Request and Intent");
    await expect(first).toContainText("**markdown**");
    await expect(first).toContainText("<b>markup</b>");
    await expect(first.locator('a, b, strong, [data-part="markdown"]')).toHaveCount(0);
    await shot(page, `fug179-compacted-open-${mode}`);
    expect(errors).toEqual([]);
  });
}

import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-217: a turn that commits, pushes twice and opens a pull request shows one compact "Opened pull request" row
// with an Open link, a bad address shows without a link, and no "Unsupported event" notice appears. Golden shots in light and dark.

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

for (const mode of ["light", "dark"] as const) {
  test(`FUG-217 ${mode}: one pull request row with an Open link, none on a bad address, no Unsupported notice`, async ({ page }) => {
    const errors = watchErrors(page);
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.addInitScript(() => {
      const opened: string[] = [];
      (globalThis as unknown as { __opened: string[] }).__opened = opened;
      const g = globalThis as unknown as { open: (url?: string | URL) => null };
      g.open = (url?: string | URL) => {
        opened.push(String(url));
        return null;
      };
    });
    await page.goto(`${server.url}/?session-preview=code-change&theme=${mode}`, { waitUntil: "networkidle" });
    const log = page.getByRole("log", { name: "Session transcript" });
    await expect(log).toBeVisible();
    await page.evaluate(async () => {
      await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
    });

    await expect(log).not.toContainText("Unsupported event");
    const rows = page.locator('[data-part="code-change-row"]');
    await expect(rows).toHaveCount(2);
    const opened = rows.filter({ hasText: "Opened pull request acme/widgets #42" });
    await expect(opened).toHaveCount(1);
    await expect(opened.getByRole("button", { name: "Open" })).toBeVisible();
    const bad = rows.filter({ hasText: "#43" });
    await expect(bad).toContainText("Opened pull request acme/widgets #43");
    await expect(bad.locator("a, button")).toHaveCount(0);

    await settle(page);
    const file = path.join(SHOTS_DIR, `fug217-code-change-${mode}.png`);
    await page.screenshot({ path: file });
    expect(fs.statSync(file).size).toBeGreaterThan(10_000);

    await opened.getByRole("button", { name: "Open" }).click();
    expect(await page.evaluate(() => (globalThis as unknown as { __opened: string[] }).__opened)).toEqual(["https://github.com/acme/widgets/pull/42"]);
    expect(errors).toEqual([]);
  });
}

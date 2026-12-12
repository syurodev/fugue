import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-270: a turn that only compacts shows its compaction row and the quiet hook rows, no "Worked for" group;
// a compaction turn that also runs a tool keeps its group.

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
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?session-preview=compaction-turns&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-270 ${mode}: a compaction-only turn has no Worked group, a compaction with a tool keeps it`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, mode);

    await expect(page.locator('[data-part="compacted-row"]')).toHaveCount(2);
    // Turn one: three bare hook rows, and the only group belongs to turn two.
    const groups = page.locator('[data-part="work-group"]');
    await expect(groups).toHaveCount(1);
    await expect(groups.first().getByRole("button", { name: /Worked/ })).toBeVisible();
    await expect(page.getByText(/Worked for 5\dms/)).toHaveCount(0);
    // Three hooks of turn one stand alone; the three of turn two sit inside the group once it opens.
    await expect(page.locator('[data-part="hook-row"]')).toHaveCount(3);
    await groups
      .first()
      .getByRole("button", { name: /Worked/ })
      .click();
    await expect(page.locator('[data-part="hook-row"]')).toHaveCount(6);

    await settle(page);
    const file = path.join(SHOTS_DIR, `fug270-compaction-turns-${mode}.png`);
    await page.screenshot({ path: file });
    expect(fs.statSync(file).size).toBeGreaterThan(10_000);
    expect(errors).toEqual([]);
  });
}

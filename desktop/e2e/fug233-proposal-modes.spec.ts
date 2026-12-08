import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-233: the team proposal card shows the mode each member will run in: the
// writers take the lead's mode, the read-only reviewer plans. Golden shots in
// both themes.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

for (const theme of ["light", "dark"] as const) {
  test(`team proposal shows each member's mode (${theme})`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 1320 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });

    await page.goto(`${server.url}/?team-preview=1&scene=proposal-modes&theme=${theme}`, { waitUntil: "networkidle" });
    await page.evaluate(async () => {
      await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
    });
    const modes = page.locator('[data-part="proposal-node-mode"]');
    await expect(modes).toHaveCount(3);
    await expect(modes.nth(0)).toHaveText("Mode: Auto (from the lead)");
    await expect(modes.nth(1)).toHaveText("Mode: Auto (from the lead)");
    await expect(modes.nth(2)).toHaveText("Mode: Plan (read-only) (a read role never writes)");
    await expect(page.getByRole("button", { name: "Approve", exact: true })).toBeVisible();

    const file = path.join(SHOTS_DIR, `fug233-proposal-modes-${theme}.png`);
    await page.screenshot({ path: file });
    expect(fs.statSync(file).size).toBeGreaterThan(10_000);

    expect(errors).toEqual([]);
    await context.close();
  });
}

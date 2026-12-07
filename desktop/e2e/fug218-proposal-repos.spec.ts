import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-218: the team proposal card shows the repository of each task and warns
// about a work item that cannot be linked yet. Golden shots in both themes.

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
  test(`team proposal with a repository per task and a work item warning (${theme})`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 960 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });

    await page.goto(`${server.url}/?team-preview=1&scene=proposal-repos&theme=${theme}`, { waitUntil: "networkidle" });
    await page.evaluate(async () => {
      await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
    });
    await expect(page.locator('[data-part="proposal-tree"]')).toBeVisible();

    const backend = page.locator('[data-part="proposal-node"][data-task="backend"]');
    await expect(backend.locator('[data-part="proposal-node-repo"]').getByText("fsap-audit-service")).toBeVisible();
    const frontend = page.locator('[data-part="proposal-node"][data-task="frontend"]');
    await expect(frontend.locator('[data-part="proposal-node-repo"]').getByText("fsap-console-web")).toBeVisible();
    await expect(page.locator('[data-part="proposal-node"][data-task="lead"] [data-part="proposal-node-repo"]')).toHaveCount(0);

    const pending = page.locator('[data-item-key="FSAP-211"]').first();
    await expect(pending).toHaveAttribute("data-unresolvable", "true");
    await expect(pending.getByText("Cannot link yet")).toBeVisible();
    await expect(page.locator('[data-item-key="FSAP-210"]').first()).not.toHaveAttribute("data-unresolvable", "true");

    const file = path.join(SHOTS_DIR, `fug218-proposal-repos-${theme}.png`);
    await page.screenshot({ path: file });
    expect(fs.statSync(file).size).toBeGreaterThan(10_000);

    expect(errors).toEqual([]);
    await context.close();
  });
}

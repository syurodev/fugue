import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-229: the team proposal card shows the base branch and the lead's context
// files, and the owner can pick another base before approving. Golden shots in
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
  test(`team proposal with a base branch and context files (${theme})`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 960 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });

    await page.goto(`${server.url}/?team-preview=1&scene=proposal-base&theme=${theme}`, { waitUntil: "networkidle" });
    await page.evaluate(async () => {
      await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
    });
    const panel = page.locator('[data-part="proposal-base"]');
    await expect(panel).toBeVisible();
    await expect(panel.getByRole("combobox", { name: "Base branch" })).toContainText("feat/FSAP-6267-keep-kong-v1");
    const files = page.locator('[data-part="proposal-context-files"]');
    await expect(files.getByText("docs/notes/kong-v1-routes.md")).toBeVisible();
    await expect(page.getByRole("button", { name: "Approve", exact: true })).toBeVisible();

    await panel.getByRole("combobox", { name: "Base branch" }).click();
    await page.getByRole("option", { name: "main", exact: true }).click();
    await expect(panel.getByText("Edited")).toBeVisible();
    await expect(page.getByRole("button", { name: "Approve with edits" })).toBeVisible();

    const file = path.join(SHOTS_DIR, `fug229-proposal-base-${theme}.png`);
    await page.screenshot({ path: file });
    expect(fs.statSync(file).size).toBeGreaterThan(10_000);

    expect(errors).toEqual([]);
    await context.close();
  });
}

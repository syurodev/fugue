import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// DA-E07 (FUG-147): the team proposal card under the strict CSP, original and edited, against the
// preview host in src/renderer/preview/teamPreview.tsx.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

const SCALES = [
  { label: "100", width: 1280, height: 900, deviceScaleFactor: 1 },
  { label: "125", width: 1024, height: 720, deviceScaleFactor: 1.25 },
] as const;

async function open(page: Page, theme: "light" | "dark") {
  await page.goto(`${server.url}/?team-preview=1&scene=proposal&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.locator('[data-part="proposal-tree"]')).toBeVisible();
}

async function shot(page: Page, name: string) {
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

for (const scale of SCALES) {
  for (const theme of ["light", "dark"] as const) {
    test(`team proposal card (${theme}, ${scale.label}%): original and edited`, async ({ browser }) => {
      const context = await browser.newContext({ viewport: { width: scale.width, height: scale.height }, deviceScaleFactor: scale.deviceScaleFactor });
      const page = await context.newPage();
      const errors: string[] = [];
      page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
      page.on("console", (msg) => {
        if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
      });
      await open(page, theme);

      const nodes = page.locator('[data-part="proposal-node"]');
      await expect(nodes).toHaveCount(4);
      await expect(page.getByText("Gate E1 team board").first()).toBeVisible();
      // backend and frontend write overlapping scopes with the reviewer: the warning is raised client side.
      await expect(page.locator('[data-part="proposal-node"]', { hasText: "Add the TaskService read model" })).toBeVisible();
      await expect(page.getByRole("button", { name: "Approve", exact: true })).toBeVisible();
      await expect(page.getByRole("button", { name: "Work alone" })).toBeVisible();
      await expect(page.getByRole("button", { name: "Reject" })).toBeVisible();
      await expect(page.getByText("Edited", { exact: true })).toHaveCount(0);
      await shot(page, `team-proposal-original-${theme}-${scale.label}`);

      await page.getByRole("button", { name: "Remove reviewer" }).click();
      await expect(page.getByText("Will be removed")).toBeVisible();
      await expect(page.getByText("Edited", { exact: true }).first()).toBeVisible();
      await expect(page.getByRole("button", { name: "Approve with edits" })).toBeVisible();
      await shot(page, `team-proposal-edited-${theme}-${scale.label}`);

      expect(errors).toEqual([]);
      await context.close();
    });
  }
}

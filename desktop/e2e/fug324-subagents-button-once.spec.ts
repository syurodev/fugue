import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { RENDERER_DIR, startRendererServer } from "./rendererServer";

// FUG-324: in the real App Frame, clicking the Subagents header button twice leaves one Subagents slot (the second click focuses it).

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

test("FUG-324: the Subagents header button focuses the open Subagents slot instead of opening another", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 800 });
  await page.goto(`${server.url}/?app-frame=1&app-frame-scenario=subagents-parallel&theme=light&preset=1-up`, { waitUntil: "networkidle" });
  const session = page.locator('[data-part="slot-host"]').filter({ has: page.getByRole("log", { name: "Session transcript" }) });
  const button = session.locator('[data-part="composer-subagents-button"]');
  await button.click();
  await expect(page.locator('[data-part="subagent-list"]')).toHaveCount(1);
  await button.click();
  await expect(page.locator('[data-part="subagent-list"]')).toHaveCount(1);
  await expect(page.locator('[data-part="slot-host"]')).toHaveCount(2);
});

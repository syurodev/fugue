import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-315: a PostgreSQL connection saved with no database shows one database node for the server default, named by the host,
// and opens it with database "" (preview host: src/renderer/preview/databasePreview.tsx, scene default-db).

test.describe.configure({ timeout: 90_000 });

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
  test(`golden screenshot (${theme}): a connection with no database shows the default database and its schemas`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    try {
      await page.goto(`${server.url}/?database-preview=1&scene=default-db&theme=${theme}`, { waitUntil: "networkidle" });
      await expect(page.locator('[data-testid="app-sidebar"]')).toBeVisible();
      await page.locator('[data-row-key="c:db-default"]').click();
      const db = page.locator('[data-part="db-row"][data-kind="database"]');
      // The default node is read with the connection, so its name is known before it is opened (FUG-316).
      await expect(page.getByText("Set a database on the connection")).toHaveCount(0);
      await expect(db).toHaveText("dev_playground");
      await db.click();
      await expect(page.locator('[data-row-key="s:db-default::public"]')).toBeVisible();
      await settle(page);
      const file = path.join(SHOTS_DIR, `database-default-db-${theme}.png`);
      await page.screenshot({ path: file });
      expect(fs.statSync(file).size).toBeGreaterThan(10_000);
    } finally {
      await context.close();
    }
  });
}

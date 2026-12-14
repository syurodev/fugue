import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-316: a PostgreSQL connection saved with no database lists every database the server offers, sorted by name; each one reads its own
// schemas and objects when it is opened (preview host: src/renderer/preview/databasePreview.tsx, scene multi-db).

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
  test(`golden screenshot (${theme}): a connection with no database lists its databases and opens each on its own`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    try {
      await page.goto(`${server.url}/?database-preview=1&scene=multi-db&theme=${theme}`, { waitUntil: "networkidle" });
      await expect(page.locator('[data-testid="app-sidebar"]')).toBeVisible();
      await page.locator('[data-row-key="c:db-default"]').click();
      const dbs = page.locator('[data-part="db-row"][data-kind="database"]');
      await expect(dbs).toHaveText(["analytics", "dev_playground", "postgres", "reporting", "staging"]);
      await page.locator('[data-row-key="d:db-default:reporting"]').click();
      await expect(page.locator('[data-row-key="s:db-default:reporting:marts"]')).toBeVisible();
      await page.locator('[data-row-key="d:db-default:analytics"]').click();
      await expect(page.locator('[data-row-key="s:db-default:analytics:events"]')).toBeVisible();
      await page.locator('[data-row-key="s:db-default:reporting:public"]').click();
      await expect(page.locator('[data-row-key="f:s:db-default:reporting:public:table"]')).toBeVisible();
      await settle(page);
      const file = path.join(SHOTS_DIR, `database-multi-db-${theme}.png`);
      await page.screenshot({ path: file });
      expect(fs.statSync(file).size).toBeGreaterThan(10_000);
    } finally {
      await context.close();
    }
  });
}

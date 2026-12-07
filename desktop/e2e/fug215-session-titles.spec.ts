import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-215: the sidebar rows and the session header show the title the vendor gave the session, as plain text
// cut by CSS with the full text in a tooltip; an untitled session keeps `Vendor · root`; the filter matches the title.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

const LONG_TITLE =
  "Swarm file creation task that keeps going well past the end of the row so the display has to cut it short with CSS and show the rest in a tooltip";

async function open(page: Page, mode: string) {
  await page.setViewportSize({ width: 1280, height: 720 });
  await page.goto(`${server.url}/?app-host=1&theme=${mode}&scenario=titles`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("app-sidebar")).toBeVisible();
}

const sidebar = (page: Page) => page.getByTestId("app-sidebar");
const row = (page: Page, text: string | RegExp) => sidebar(page).locator('[data-part="sidebar-item"]').filter({ hasText: text });
/** The kit tooltip's popup (Base UI renders it without a role). */
const tip = (page: Page) => page.locator('[data-open][class*="shadow-float"]');

test("FUG-215: rows show the vendor's title as text, untitled ones keep vendor and root", async ({ page }) => {
  await open(page, "light");
  await expect(row(page, "Bloom filter false positives")).toHaveCount(1);
  // Markdown characters stay characters: no emphasis, link or code element is rendered in the row.
  const markdownRow = row(page, "Fix the **login** [bug](http://x) in `auth`");
  await expect(markdownRow).toHaveCount(1);
  expect(await markdownRow.locator("strong, em, a, code").count()).toBe(0);
  await expect(row(page, "Claude · docs")).toHaveCount(1);
  // The long title is cut by CSS, not by the data: the row's label is narrower than its text.
  const longLabel = row(page, "Swarm file creation").locator("span.truncate").first();
  await expect(longLabel).toHaveText(LONG_TITLE);
  expect(await longLabel.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true);
});

test("FUG-215: the full title shows in a tooltip on the row and the header", async ({ page }) => {
  await open(page, "light");
  await row(page, "Swarm file creation").hover();
  await expect(tip(page)).toContainText(LONG_TITLE);
  await row(page, "Swarm file creation").click();
  const header = page.locator('[data-part="slot-header"] h2').first();
  await expect(header).toHaveText(LONG_TITLE);
  await page.mouse.move(0, 0);
  await header.hover();
  await expect(tip(page)).toContainText(LONG_TITLE);
});

test("FUG-215: the filter matches the title", async ({ page }) => {
  await open(page, "light");
  await sidebar(page).getByPlaceholder("Filter sessions...").fill("bloom");
  await expect(row(page, "Bloom filter false positives")).toHaveCount(1);
  await expect(row(page, "Claude · docs")).toHaveCount(0);
  await expect(row(page, "Swarm file creation")).toHaveCount(0);
});

for (const mode of ["light", "dark"] as const) {
  test(`FUG-215: golden of the sidebar and the session header with titles (${mode})`, async ({ page }) => {
    await open(page, mode);
    await row(page, "Bloom filter false positives").click();
    const header = page.locator('[data-part="slot-header"] h2').first();
    await expect(header).toHaveText("Bloom filter false positives");
    await page.mouse.move(640, 600);
    const file = path.join(SHOTS_DIR, `fug-215-session-titles-${mode}.png`);
    await page.screenshot({ path: file, clip: { x: 0, y: 0, width: 1280, height: 420 } });
    expect(fs.statSync(file).size).toBeGreaterThan(1_000);
  });
}

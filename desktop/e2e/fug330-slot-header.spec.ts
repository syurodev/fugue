import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-330: the slot header has no kind badge. The icon names the kind (accessible name + tooltip), the title gets the
// width, and the subtitle shows by the slot's own width (a container query), not the window's.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

test.use({ timezoneId: "UTC", locale: "en-US" });

async function open(page: Page, mode: string): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  await page.setViewportSize({ width: 1500, height: 700 });
  await page.goto(`${server.url}/?app-frame=1&app-frame-scenario=subagents-long&theme=${mode}&platform=linux&preset=1-up`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  const session = page.locator('[data-part="slot-host"]').filter({ has: page.getByRole("log", { name: "Session transcript" }) });
  await session.locator('[data-part="composer-subagents-button"]').click();
  await expect(page.locator('[data-part="slot-container"]')).toHaveCount(2);
  await settle(page);
  return errors;
}

async function shot(page: Page, name: string, band: Locator): Promise<void> {
  const grid = (await page.getByTestId("slot-grid").boundingBox()) ?? { x: 0, y: 0, width: 1500 };
  const file = path.join(SHOTS_DIR, name);
  await page.mouse.move(0, 0);
  await page.screenshot({ path: file, clip: { x: grid.x, y: grid.y, width: grid.width, height: 220 } });
  expect(fs.statSync(file).size).toBeGreaterThan(1_000);
  await expect(band.first()).toBeVisible();
}

async function expectNoBadge(page: Page): Promise<void> {
  for (const header of await page.locator('[data-part="slot-header"]').all()) {
    // Nothing between the title and the frame's buttons is a pill: no element in the title block carries a badge part.
    await expect(header.locator('[data-part="badge"], [data-slot="badge"]')).toHaveCount(0);
  }
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-330 ${mode}: a session slot and the Subagents slot have no kind badge, the icon names the kind`, async ({ page }) => {
    const errors = await open(page, mode);
    const session = page.locator('[data-part="slot-container"]').filter({ has: page.getByRole("log", { name: "Session transcript" }) });
    const subagents = page.locator('[data-part="slot-container"]').filter({ has: page.getByRole("img", { name: "Subagents", exact: true }) });
    await expect(session).toHaveCount(1);
    await expect(subagents).toHaveCount(1);
    // Reachable by their slot labels; the kind is the icon's name.
    await expect(page.getByRole("region", { name: /slot$/ })).toHaveCount(2);
    await expect(session.getByRole("img", { name: "Session", exact: true })).toHaveCount(1);
    await expect(subagents.locator('[data-part="slot-header"]').getByText("Subagents", { exact: true })).toHaveCount(1);
    await expectNoBadge(page);
    await shot(page, `fug330-slot-headers-${mode}.png`, session.locator('[data-part="slot-header"]'));
    // The tooltip carries the kind name on hover.
    await session.locator('[data-part="slot-kind-icon"]').hover();
    await expect(page.locator(`[data-open][class*="shadow-float"]`)).toContainText("Session");
    expect(errors).toEqual([]);
  });

  test(`FUG-330 ${mode}: a slot at the 280px minimum keeps its title and buttons, the subtitle drops out`, async ({ page }) => {
    const errors = await open(page, mode);
    const handle = page.getByTestId("slot-resize-column-1");
    const b = await handle.boundingBox();
    if (!b) throw new Error("no column handle");
    await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
    await page.mouse.down();
    await page.mouse.move(b.x + 900, b.y + b.height / 2, { steps: 8 });
    await page.mouse.up();
    await settle(page);
    const narrow = page.locator('[data-part="slot-grid-column"]').nth(1).locator('[data-part="slot-container"]');
    const width = (await narrow.boundingBox())?.width ?? 0;
    expect(width).toBeLessThan(290);
    const header = narrow.locator('[data-part="slot-header"]');
    await expect(header.locator("h2")).toBeVisible();
    expect(await header.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
    await expectNoBadge(page);
    await shot(page, `fug330-slot-header-narrow-${mode}.png`, header);
    expect(errors).toEqual([]);
  });
}

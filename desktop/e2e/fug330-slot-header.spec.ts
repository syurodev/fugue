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

  test(`FUG-330 ${mode}: the subtitle follows the slot's own width, a 280px Session slot keeps its title and buttons`, async ({ page }) => {
    const errors = await open(page, mode);
    const session = page.locator('[data-part="slot-container"]').filter({ has: page.getByRole("log", { name: "Session transcript" }) });
    const header = session.locator('[data-part="slot-header"]');
    const subtitle = header.getByText("fugue-harness", { exact: true });
    const display = () =>
      subtitle.evaluate((el) => (globalThis as unknown as { getComputedStyle(e: unknown): { display: string } }).getComputedStyle(el).display);
    // Wide (the 2-up default, far above the container threshold): the subtitle shows.
    expect((await session.boundingBox())?.width ?? 0).toBeGreaterThan(500);
    expect(await display()).toBe("block");
    // Drag the column gutter to the left: the Session column goes to its 280px minimum.
    const handle = page.getByTestId("slot-resize-column-1");
    const b = await handle.boundingBox();
    if (!b) throw new Error("no column handle");
    await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
    await page.mouse.down();
    await page.mouse.move(b.x - 900, b.y + b.height / 2, { steps: 8 });
    await page.mouse.up();
    await settle(page);
    expect((await session.boundingBox())?.width ?? 0).toBeLessThan(290);
    expect(await display()).toBe("none");
    await expect(header.locator("h2")).toBeVisible();
    await expect(header.getByRole("button", { name: /Link task/ })).toBeVisible();
    expect(await header.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
    await expectNoBadge(page);
    await shot(page, `fug330-slot-header-narrow-${mode}.png`, header);
    expect(errors).toEqual([]);
  });
}

/** Drags the gutter between the two columns until the Session column (the first one) is `target` px wide. */
async function sessionWidth(page: Page, session: Locator, target: number): Promise<number> {
  const handle = page.getByTestId("slot-resize-column-1");
  const b = await handle.boundingBox();
  const now = (await session.boundingBox())?.width ?? 0;
  if (!b) throw new Error("no column handle");
  await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
  await page.mouse.down();
  await page.mouse.move(b.x + b.width / 2 + (target - now), b.y + b.height / 2, { steps: 8 });
  await page.mouse.up();
  await settle(page);
  return (await session.boundingBox())?.width ?? 0;
}

for (const width of [280, 320, 640]) {
  test(`FUG-334: a ${width}px Session slot keeps a readable title and a reachable Link task button`, async ({ page }) => {
    const errors = await open(page, "light");
    const session = page.locator('[data-part="slot-container"]').filter({ has: page.getByRole("log", { name: "Session transcript" }) });
    const got = await sessionWidth(page, session, width);
    expect(Math.abs(got - width)).toBeLessThan(12);
    const header = session.locator('[data-part="slot-header"]');
    const title = header.locator("h2");
    const titleWidth = (await title.boundingBox())?.width ?? 0;
    const button = header.getByTestId("task-button");
    await expect(button).toBeVisible();
    await expect(button).toHaveAccessibleName("Link task");
    const label = button.locator('[data-part="task-button-label"]');
    const labelDisplay = await label.evaluate(
      (el) => (globalThis as unknown as { getComputedStyle(e: unknown): { display: string } }).getComputedStyle(el).display,
    );
    expect(await header.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
    // The three frame buttons stay reachable inside the header.
    for (const name of [/^Maximize /, /^Close /]) await expect(header.getByRole("button", { name }).first()).toBeVisible();
    if (width < 340) {
      expect(labelDisplay).toBe("none");
      expect(titleWidth).toBeGreaterThanOrEqual(60);
      await button.hover();
      await expect(page.locator('[data-open][class*="shadow-float"]')).toContainText("Link task");
    } else {
      expect(labelDisplay).not.toBe("none");
      await expect(label).toHaveText("Link task");
    }
    expect(errors).toEqual([]);
  });
}

test("FUG-330: dragging a slot by its icon keeps the kind tooltip closed, and it works again after the drop", async ({ page }) => {
  const errors = await open(page, "light");
  const tip = page.locator('[data-open][class*="shadow-float"]');
  // The first slot is not draggable; the second one (Subagents) is.
  const icon = page.locator('[data-part="slot-container"]').nth(1).locator('[data-part="slot-kind-icon"]');
  await icon.hover();
  await expect(tip).toContainText("Subagents");
  const b = await icon.boundingBox();
  if (!b) throw new Error("no icon");
  await page.mouse.down();
  await page.mouse.move(b.x + 400, b.y + 120, { steps: 10 });
  await expect(page.locator('[data-slot-dragging="true"]')).toHaveCount(1);
  await page.mouse.move(b.x + 700, b.y + 140, { steps: 10 });
  await expect(tip).toHaveCount(0);
  await page.mouse.up();
  await settle(page);
  await page.mouse.move(700, 600);
  await expect(tip).toHaveCount(0);
  await page.locator('[data-part="slot-kind-icon"][data-kind="subagents"]').hover();
  await expect(tip).toContainText("Subagents");
  expect(errors).toEqual([]);
});

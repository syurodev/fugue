import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) {
    throw new Error("out/renderer/index.html missing — run electron-vite build first");
  }
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

interface ViewTransitionGlobal {
  document: { startViewTransition?: (cb?: () => void) => unknown };
  __vtStarts?: number;
}

// A resize must never run through a view transition (FUG-190 motion); count every one that starts.
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const g = globalThis as unknown as ViewTransitionGlobal;
    g.__vtStarts = 0;
    const original = g.document.startViewTransition?.bind(g.document);
    if (!original) return;
    g.document.startViewTransition = (cb) => {
      g.__vtStarts = (g.__vtStarts ?? 0) + 1;
      return original(cb);
    };
  });
});

const viewTransitions = (page: Page): Promise<number> => page.evaluate(() => (globalThis as unknown as ViewTransitionGlobal).__vtStarts ?? 0);

async function open(page: Page, mode: "light" | "dark", preset: "2-up" | "2x2" = "2-up"): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  await page.goto(`${server.url}/?app-frame=1&theme=${mode}&platform=linux&preset=${preset}`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("app-sidebar")).toBeVisible();
  await settle(page);
  return errors;
}

async function box(el: Locator) {
  const b = await el.boundingBox();
  if (!b) throw new Error("element has no box");
  return b;
}

/** Presses a handle and moves it by (dx, dy) px; the caller releases the button. */
async function drag(page: Page, handle: Locator, dx: number, dy: number): Promise<void> {
  const b = await box(handle);
  const x = b.x + b.width / 2;
  const y = b.y + b.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + dx / 2, y + dy / 2, { steps: 4 });
  await page.mouse.move(x + dx, y + dy, { steps: 4 });
}

const shot = (page: Page, name: string, mode: string) => page.screenshot({ path: path.join(SHOTS_DIR, `fug320-${name}-${mode}-100.png`) });

for (const mode of ["light", "dark"] as const) {
  test.describe(`resize (${mode})`, () => {
    test("sidebar: drag to min and max, reset, keys and Escape", async ({ page }) => {
      const errors = await open(page, mode);
      const sidebar = page.getByTestId("app-sidebar");
      const handle = page.getByTestId("sidebar-resize-handle");
      expect((await box(sidebar)).width).toBeCloseTo(260, 0);
      await expect(handle).toHaveAttribute("aria-valuenow", "260");
      await expect(handle).toHaveAttribute("aria-valuemin", "200");
      await expect(handle).toHaveAttribute("aria-valuemax", "480");

      // Escape during a drag puts the start width back, and the width follows the pointer with no transition.
      await drag(page, handle, 100, 0);
      expect((await box(sidebar)).width).toBeCloseTo(360, 0);
      expect(await page.locator('[data-part="app-shell-sidebar"]').evaluate((el) => el.getAttribute("data-resizing"))).toBe("true");
      await page.keyboard.press("Escape");
      await page.mouse.up();
      expect((await box(sidebar)).width).toBeCloseTo(260, 0);

      await drag(page, handle, -400, 0);
      await page.mouse.up();
      await settle(page);
      expect((await box(sidebar)).width).toBeCloseTo(200, 0);
      await shot(page, "sidebar-min", mode);

      await drag(page, handle, 900, 0);
      await page.mouse.up();
      await settle(page);
      expect((await box(sidebar)).width).toBeCloseTo(480, 0);
      await shot(page, "sidebar-max", mode);

      await handle.dblclick();
      await settle(page);
      expect((await box(sidebar)).width).toBeCloseTo(260, 0);

      await handle.focus();
      await page.keyboard.press("ArrowRight");
      await settle(page);
      expect((await box(sidebar)).width).toBeCloseTo(276, 0);
      await page.keyboard.press("Shift+ArrowRight");
      await settle(page);
      expect((await box(sidebar)).width).toBeCloseTo(340, 0);
      await page.keyboard.press("Home");
      await settle(page);
      expect((await box(sidebar)).width).toBeCloseTo(200, 0);
      await page.keyboard.press("End");
      await settle(page);
      expect((await box(sidebar)).width).toBeCloseTo(480, 0);

      expect(await viewTransitions(page)).toBe(0);
      expect(errors).toEqual([]);
    });

    test("columns: unequal weights, 280px minimum, reset, and no slot reorder drag", async ({ page }) => {
      const errors = await open(page, mode);
      await page.getByRole("button", { name: "Split Approvals Inbox right" }).click();
      await expect(page.locator('[data-part="slot-grid-column"]')).toHaveCount(3);
      await settle(page);
      const before = await viewTransitions(page);
      const cols = page.locator('[data-part="slot-grid-column"]');
      const handle = page.getByTestId("slot-resize-column-1");
      const startWidths = await Promise.all([0, 1, 2].map(async (i) => (await box(cols.nth(i))).width));

      await drag(page, handle, -80, 0);
      await expect(page.getByTestId("slot-drop-indicator")).toHaveCount(0);
      const mid = await Promise.all([0, 1, 2].map(async (i) => (await box(cols.nth(i))).width));
      expect(mid[0]).toBeCloseTo((startWidths[0] ?? 0) - 80, 0);
      expect(mid[1]).toBeCloseTo((startWidths[1] ?? 0) + 80, 0);
      expect(mid[2]).toBeCloseTo(startWidths[2] ?? 0, 0);
      await page.mouse.up();
      await settle(page);

      // The neighbour never goes under 280px.
      await drag(page, handle, 900, 0);
      await page.mouse.up();
      await settle(page);
      expect((await box(cols.nth(1))).width).toBeGreaterThanOrEqual(279.5);
      expect((await box(cols.nth(1))).width).toBeLessThanOrEqual(281);

      await handle.dblclick();
      await settle(page);
      const reset = await Promise.all([1, 2].map(async (i) => (await box(cols.nth(i))).width));
      expect(reset[0]).toBeCloseTo(reset[1] ?? 0, 0);

      // Unequal weights for the shot: the first column narrower, the middle one wider.
      await drag(page, page.getByTestId("slot-resize-column-1"), -70, 0);
      await page.mouse.up();
      await drag(page, page.getByTestId("slot-resize-column-2"), -12, 0);
      await page.mouse.up();
      await settle(page);
      await shot(page, "three-columns-unequal", mode);

      expect(await viewTransitions(page)).toBe(before);
      expect(errors).toEqual([]);
    });

    test("rows: unequal heights and the 160px minimum", async ({ page }) => {
      const errors = await open(page, mode, "2x2");
      const before = await viewTransitions(page);
      const column = page.locator('[data-part="slot-grid-column"]').first();
      const hosts = column.locator('[data-part="slot-host"]');
      const handle = page.getByTestId("slot-resize-row-0");
      await expect(handle).toHaveAttribute("aria-orientation", "horizontal");
      const [top, bottom] = [(await box(hosts.nth(0))).height, (await box(hosts.nth(1))).height];

      await drag(page, handle, 0, 140);
      expect((await box(hosts.nth(0))).height).toBeCloseTo(top + 140, 0);
      expect((await box(hosts.nth(1))).height).toBeCloseTo(bottom - 140, 0);
      await page.mouse.up();
      await settle(page);
      await shot(page, "rows-unequal", mode);

      await drag(page, handle, 0, 2000);
      await page.mouse.up();
      await settle(page);
      expect((await box(hosts.nth(1))).height).toBeGreaterThanOrEqual(159.5);
      expect((await box(hosts.nth(1))).height).toBeLessThanOrEqual(161);

      await handle.dblclick();
      await settle(page);
      expect((await box(hosts.nth(0))).height).toBeCloseTo((await box(hosts.nth(1))).height, 0);

      await handle.focus();
      await page.keyboard.press("ArrowDown");
      await settle(page);
      expect((await box(hosts.nth(0))).height).toBeCloseTo((await box(hosts.nth(1))).height + 32, 0);

      expect(await viewTransitions(page)).toBe(before);
      expect(errors).toEqual([]);
    });

    test("a lone or maximized column and row fill the space even with a weight below 1", async ({ page }) => {
      const errors = await open(page, mode);
      const grid = page.getByTestId("slot-grid");
      // Shrink the second column to its 280px minimum: its weight is now well under 1.
      await drag(page, page.getByTestId("slot-resize-column-1"), 900, 0);
      await page.mouse.up();
      await settle(page);
      expect((await box(page.locator('[data-part="slot-grid-column"]').nth(1))).width).toBeLessThan(290);
      await page
        .getByTestId("slot-slot-2")
        .getByRole("button", { name: /^Maximize / })
        .click();
      await settle(page);
      const gridWidth = (await box(grid)).width;
      expect((await box(page.locator('[data-part="slot-grid-column"]').nth(1))).width).toBeCloseTo(gridWidth, 0);
      expect(errors).toEqual([]);
    });

    test("a maximized row with a weight below 1 fills its column", async ({ page }) => {
      const errors = await open(page, mode, "2x2");
      // Drag the row gutter up to the 160px minimum: the top row's weight is now well under 1.
      await drag(page, page.getByTestId("slot-resize-row-0"), 0, -2000);
      await page.mouse.up();
      await settle(page);
      const column = page.locator('[data-part="slot-grid-column"]').first();
      const hosts = column.locator('[data-part="slot-host"]');
      expect((await box(hosts.nth(0))).height).toBeLessThan(170);
      await page
        .getByTestId("slot-slot-1")
        .getByRole("button", { name: /^Maximize / })
        .click();
      await settle(page);
      expect((await box(hosts.nth(0))).height).toBeCloseTo((await box(column)).height, 0);
      expect(errors).toEqual([]);
    });
  });
}

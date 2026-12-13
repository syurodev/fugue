import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-265 follow-up: the File slot's tab row (open-file tabs, then path, size and actions, one 36 px row) shows no scrollbar,
// not even where the system draws a classic one (Linux here, macOS with a mouse or "Show scroll bars: Always"). Tabs that do
// not fit stay reachable: the wheel scrolls the strip sideways, the active tab scrolls into view, and the keys still switch.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

const sidebar = (page: Page) => page.getByTestId("app-sidebar");
const tree = (page: Page) => sidebar(page).getByRole("tree", { name: "Files" });
const row = (page: Page, name: string | RegExp) => tree(page).getByRole("treeitem", { name });
const strip = (page: Page) => page.locator('[data-part="file-tabs"]');
const tabs = (page: Page) => page.locator('[data-part="file-tab"]');
const tabRow = (page: Page) => page.locator('[data-part="file-tab-row"]');

/** What the editor area (everything under the tab row) occupies, and the tab row itself. */
async function geometry(page: Page): Promise<{ row: { y: number; height: number }; below: { y: number; height: number } }> {
  const rowBox = await tabRow(page).boundingBox();
  const below = await page.locator('[data-part="file-viewer"] > :nth-child(2)').boundingBox();
  if (!rowBox || !below) throw new Error("no tab row or editor area");
  return { row: { y: rowBox.y, height: rowBox.height }, below: { y: below.y, height: below.height } };
}

/** The tab names, in order. */
const names = (page: Page): Promise<string[]> => tabs(page).locator('[role="tab"]').allInnerTexts();

async function openFiles(page: Page, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1700, height: 900 });
  await page.goto(`${server.url}/?app-host=1&scenario=files&theme=${mode}`, { waitUntil: "networkidle" });
  await sidebar(page).getByRole("treeitem").first().click();
  await page.getByRole("button", { name: /^Files/ }).click();
  await expect(tree(page)).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

const within = async (inner: Locator, outer: Locator): Promise<boolean> => {
  const a = await inner.boundingBox();
  const b = await outer.boundingBox();
  if (!a || !b) return false;
  return a.x >= b.x - 0.5 && a.x + a.width <= b.x + b.width + 0.5;
};

for (const mode of ["light", "dark"] as const) {
  test(`FUG-265 ${mode}: a crowded tab row has no scrollbar, keeps its 36 px row, and every tab stays reachable`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await openFiles(page, mode);

    await row(page, "package.json").click();
    await expect(tabs(page)).toHaveCount(1);
    const alone = await geometry(page);
    expect(alone.row.height).toBe(36);

    // Ten files open: far more tabs than the strip has room for.
    await row(page, "README.md").click();
    await row(page, ".gitignore").click();
    await row(page, "src").click();
    await row(page, "index.ts").click();
    await row(page, "renderer").click();
    await row(page, "App.tsx").click();
    await row(page, "HostFrame.tsx").click();
    await row(page, "main.tsx").click();
    await row(page, "kit").click();
    await row(page, "Button.tsx").click();
    await row(page, /^main$/).click();
    await row(page, "appMenu.ts").click();
    await expect(tabs(page)).toHaveCount(9);
    await row(page, /^reference/).focus();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(tabs(page)).toHaveCount(10);

    // The strip overflows, and nothing of that shows: no bar by the computed style, none in the layout.
    const bar = await strip(page).evaluate((el) => ({
      overflows: el.scrollWidth > el.clientWidth,
      gutter: el.offsetHeight - el.clientHeight,
      height: el.getBoundingClientRect().height,
      scrollHeight: el.scrollHeight,
      clientHeight: el.clientHeight,
    }));
    expect(bar.overflows).toBe(true);
    await expect(strip(page)).toHaveCSS("scrollbar-width", "none");
    expect(bar.gutter).toBe(0);
    await expect(strip(page)).toHaveCSS("overflow-y", "hidden");
    expect(bar.scrollHeight).toBeLessThanOrEqual(bar.clientHeight);
    // The strip is the default shadcn tabs list (32 px), centred in the 36 px row (FUG-312).
    expect(bar.height).toBe(32);

    // The row is still 36 px and the editor area did not move or change size.
    const crowded = await geometry(page);
    expect(crowded).toEqual(alone);

    // The path, size and actions keep their place on the right of the tabs.
    const stripBox = await strip(page).boundingBox();
    const pathBox = await page.locator('[data-part="file-path"]').boundingBox();
    if (!stripBox || !pathBox) throw new Error("no strip or path");
    expect(pathBox.x).toBeGreaterThanOrEqual(stripBox.x + stripBox.width - 0.5);
    const rowBox = await tabRow(page).boundingBox();
    if (!rowBox) throw new Error("no row");
    expect(stripBox.width).toBeLessThanOrEqual(rowBox.width * 0.65 + 1);

    // The last tab opened is the active one and is in view.
    const all = await names(page);
    expect(all).toHaveLength(10);
    await expect(page.locator('[data-part="file-tab"][data-selected] [role="tab"]')).toHaveText(all[9] ?? "");
    expect(await within(tabs(page).last(), strip(page))).toBe(true);

    // The wheel turns sideways on the strip: down goes toward the end, up toward the start.
    await strip(page).evaluate((el) => {
      el.scrollLeft = 0;
    });
    await page.mouse.move(stripBox.x + stripBox.width / 2, stripBox.y + stripBox.height / 2);
    // A slot that has just opened is still in its view transition, which takes every hit test: wait until the strip is hit.
    await expect
      .poll(() =>
        page.evaluate(
          ([x, y]) => {
            const doc = (globalThis as unknown as { document: { elementFromPoint(x: number, y: number): { closest(s: string): unknown } | null } }).document;
            return doc.elementFromPoint(x as number, y as number)?.closest('[data-part="file-tabs"]') != null;
          },
          [stripBox.x + stripBox.width / 2, stripBox.y + stripBox.height / 2],
        ),
      )
      .toBe(true);
    await page.mouse.wheel(0, 240);
    await expect.poll(() => strip(page).evaluate((el) => el.scrollLeft)).toBeGreaterThan(50);
    const moved = await strip(page).evaluate((el) => el.scrollLeft);
    await page.mouse.wheel(0, -120);
    await expect.poll(() => strip(page).evaluate((el) => el.scrollLeft)).toBeLessThan(moved);

    // Keys still switch tabs, and the tab they select comes into view: End goes to the last tab, Home to the first.
    await strip(page).evaluate((el) => {
      el.scrollLeft = 0;
    });
    await tabs(page).first().locator('[role="tab"]').focus();
    await page.keyboard.press("End");
    await page.keyboard.press("Enter");
    await expect(page.locator('[data-part="file-tab"][data-selected] [role="tab"]')).toHaveText(all[9] ?? "");
    await expect.poll(() => within(tabs(page).last(), strip(page))).toBe(true);
    await page.keyboard.press("Home");
    await page.keyboard.press("Enter");
    await expect(page.locator('[data-part="file-tab"][data-selected] [role="tab"]')).toHaveText(all[0] ?? "");
    await expect.poll(() => within(tabs(page).first(), strip(page))).toBe(true);
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("Enter");
    await expect(page.locator('[data-part="file-tab"][data-selected] [role="tab"]')).toHaveText(all[1] ?? "");

    // Clicking a tab that is cut off at the edge brings it fully into view.
    await page.keyboard.press("Home");
    await page.keyboard.press("Enter");
    await strip(page).evaluate((el) => {
      el.scrollLeft = 50;
    });
    await tabs(page).nth(1).locator('[role="tab"]').click();
    await expect(page.locator('[data-part="file-tab"][data-selected] [role="tab"]')).toHaveText(all[1] ?? "");
    await strip(page).evaluate((el) => {
      el.scrollLeft = 50;
    });
    expect(await within(tabs(page).first(), strip(page))).toBe(false);
    await tabs(page)
      .first()
      .locator('[role="tab"]')
      .click({ position: { x: 100, y: 18 } });
    await expect(page.locator('[data-part="file-tab"][data-selected] [role="tab"]')).toHaveText(all[0] ?? "");
    await expect.poll(() => within(tabs(page).first(), strip(page))).toBe(true);

    // Quick open on an open file focuses its tab, and the strip follows to it.
    await page.keyboard.press("Control+p");
    const dialog = page.getByRole("dialog");
    await dialog.getByRole("combobox").fill("appMenu");
    await expect(dialog.locator('[data-part="quick-open-item"]').first()).toContainText("appMenu.ts");
    await page.keyboard.press("Enter");
    await expect(dialog).toHaveCount(0);
    await expect(tabs(page)).toHaveCount(10);
    await expect(page.locator('[data-part="file-tab"][data-selected] [role="tab"]')).toHaveText("appMenu.ts");
    await expect.poll(() => within(page.locator('[data-part="file-tab"][data-selected]'), strip(page))).toBe(true);
    expect(await geometry(page)).toEqual(alone);

    // Evidence: eight tabs open and the active one near the end.
    await page.getByRole("button", { name: "Close appMenu.ts" }).click();
    await page.getByRole("button", { name: "Close glossary.md" }).click();
    await expect(tabs(page)).toHaveCount(8);
    await tabs(page).nth(6).locator('[role="tab"]').click();
    await expect.poll(() => within(page.locator('[data-part="file-tab"][data-selected]'), strip(page))).toBe(true);
    expect(await geometry(page)).toEqual(alone);
    await settle(page);
    const file = path.join(SHOTS_DIR, `fug265-tab-row-without-scrollbar-${mode}.png`);
    await page
      .locator('[data-part="slot-container"]')
      .filter({ has: strip(page) })
      .screenshot({ path: file });
    expect(fs.statSync(file).size).toBeGreaterThan(1_000);
    expect(errors).toEqual([]);
  });
}

// A narrow File slot with one tab: the tab fits (its name is cut) instead of scrolling, and nothing else of the strip shows.
const GUARD = "internal/git/guard.go";
for (const mode of ["light", "dark"] as const) {
  test(`FUG-265 ${mode}: in a narrow File slot a lone tab fits, with no scrollbar of either direction and a 32 px strip in the 36 px row`, async ({ page }) => {
    const problems: string[] = [];
    page.on("pageerror", (err) => problems.push(err.message));
    await page.setViewportSize({ width: 560, height: 860 });
    await page.goto(`${server.url}/?session-preview=file-editor&theme=${mode}`, { waitUntil: "networkidle" });
    const session = page.locator('[data-testid="slot-preview"]');
    const header = session.getByRole("button", { name: /Worked for/ });
    await header.press("Enter");
    await session.locator('[data-part="tool-row"][data-verb="read"] [data-part="file-badge"]').first().click();
    const slot = page.locator('[data-testid="slot-file"]');
    await expect(slot.locator(`[data-part="file-viewer"][data-path="${GUARD}"]`)).toBeVisible();
    await expect(tabs(page)).toHaveCount(1);
    await settle(page);

    const slotBox = await slot.boundingBox();
    expect(slotBox?.width ?? 0).toBeLessThan(300);
    const m = await strip(page).evaluate((el) => {
      const tab = el.querySelector('[data-part="file-tab"]');
      const box = tab?.getBoundingClientRect();
      const own = el.getBoundingClientRect();
      return {
        scrollWidth: el.scrollWidth,
        clientWidth: el.clientWidth,
        gutterX: el.offsetHeight - el.clientHeight,
        gutterY: el.offsetWidth - el.clientWidth,
        height: own.height,
        scrollHeight: el.scrollHeight,
        clientHeight: el.clientHeight,
        tabLeft: box?.left ?? -1,
        tabRight: box?.right ?? -1,
        stripLeft: own.left,
        stripRight: own.right,
      };
    });
    await expect(strip(page)).toHaveCSS("scrollbar-width", "none");
    await expect(strip(page)).toHaveCSS("overflow-y", "hidden");
    expect(m.gutterX).toBe(0);
    expect(m.gutterY).toBe(0);
    expect(m.height).toBe(32);
    expect(m.scrollHeight).toBeLessThanOrEqual(m.clientHeight);
    // Nothing to scroll: the tab sits inside the strip, whole.
    expect(m.scrollWidth).toBeLessThanOrEqual(m.clientWidth);
    expect(m.tabLeft).toBeGreaterThanOrEqual(m.stripLeft - 0.5);
    expect(m.tabRight).toBeLessThanOrEqual(m.stripRight + 0.5);
    expect((await tabRow(page).boundingBox())?.height).toBe(36);
    // The slot header names the kind once: the title "File" and no second "File" badge.
    await expect(slot.locator('[data-part="slot-header"]').getByText("File", { exact: true })).toHaveCount(1);
    // The path and size give way whole in a slot this narrow, and the actions stay.
    await expect(slot.locator('[data-part="file-path"]')).toBeHidden();
    await expect(slot.getByRole("button", { name: "Edit" })).toBeVisible();
    await page.mouse.move(0, 0);
    await settle(page);
    const file = path.join(SHOTS_DIR, `fug265-tab-row-narrow-${mode}.png`);
    await slot.screenshot({ path: file });
    expect(fs.statSync(file).size).toBeGreaterThan(1_000);
    expect(problems).toEqual([]);
  });
}

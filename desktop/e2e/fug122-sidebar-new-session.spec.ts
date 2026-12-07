import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-122: the quick "New session" button on a sidebar workspace row opens a draft locked to that workspace,
// makes no RPC, and is disabled with the reason while the workspace has no source folder.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

const starts = (page: Page) => page.evaluate(`globalThis.__fugueFrameHost.starts()`) as Promise<number>;

async function open(page: Page, mode: string, query = "") {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?app-host=1&theme=${mode}${query}`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("app-sidebar")).toBeVisible();
}

const sidebar = (page: Page) => page.getByTestId("app-sidebar");
const quick = (page: Page, workspace: string) => sidebar(page).getByRole("button", { name: new RegExp(`^New session in ${workspace}`) });
/** The kit tooltip's popup (Base UI renders it without a role). */
const tip = (page: Page) => page.locator('[data-open][class*="shadow-float"]');
const rowOf = (page: Page, workspace: string) => sidebar(page).locator('[data-part="sidebar-section-header"]').filter({ hasText: workspace });

/** The row's header plus room below it for the tooltip, as a clip of the sidebar; a long tooltip reaches past the sidebar's right edge. */
async function shot(page: Page, row: Locator, name: string, extraWidth = 0) {
  const box = await row.boundingBox();
  expect(box).not.toBeNull();
  if (!box) return;
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file, clip: { x: box.x, y: Math.max(0, box.y - 8), width: box.width + extraWidth, height: 84 } });
  expect(fs.statSync(file).size).toBeGreaterThan(1_000);
}

test("FUG-122: the button opens a draft locked to its workspace, with the composer focused and no RPC", async ({ page }) => {
  await open(page, "light");
  await rowOf(page, "base-doc").hover();
  await quick(page, "base-doc").click();
  await expect(page.getByTestId("draft-empty-state")).toBeVisible();
  await expect(page.locator('[data-part="composer-chip-row"]')).toContainText("base-doc");
  await expect(page.getByPlaceholder("Message Fugue, / for commands")).toBeFocused();
  expect(await starts(page)).toBe(0);
});

test("FUG-122: Tab reaches the button right before the workspace menu, and Enter activates it", async ({ page }) => {
  await open(page, "light");
  const names = await rowOf(page, "fugue")
    .getByRole("button")
    .evaluateAll((els) => els.map((el) => el.getAttribute("aria-label") ?? el.textContent ?? ""));
  expect(names.slice(-2)).toEqual(["New session in fugue", "fugue actions"]);

  await rowOf(page, "fugue").getByRole("button", { name: "fugue", exact: true }).focus();
  await page.keyboard.press("Tab");
  await expect(quick(page, "fugue")).toBeFocused();
  await expect(quick(page, "fugue")).toBeVisible();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("draft-empty-state")).toBeVisible();
  await expect(page.locator('[data-part="composer-chip-row"]')).toContainText("fugue");
  expect(await starts(page)).toBe(0);
});

test("FUG-122: with no source folder the button is disabled, says why, and opens nothing", async ({ page }) => {
  await open(page, "light", "&scenario=rootless");
  await rowOf(page, "base-doc").hover();
  const button = quick(page, "base-doc");
  await expect(button).toHaveAttribute("aria-disabled", "true");
  await expect(button).toHaveAccessibleName("New session in base-doc, unavailable");
  await button.hover();
  await expect(tip(page)).toContainText("base-doc has no source folder");
  await button.click({ force: true });
  // The draft the page started with is still the one open: it is not locked to base-doc.
  await expect(page.locator('[data-part="composer-chip-row"]')).not.toContainText("base-doc");
  // The workspace that has a folder is not affected.
  await expect(quick(page, "fugue")).toHaveAttribute("aria-disabled", "false");
});

for (const mode of ["light", "dark"] as const) {
  test(`FUG-122: ${mode} goldens of the row at rest, on hover and with the tooltip`, async ({ page }) => {
    await open(page, mode);
    const row = rowOf(page, "fugue");
    await page.mouse.move(900, 700);
    await expect(quick(page, "fugue")).toHaveCSS("opacity", "0");
    await shot(page, row, `fug122-row-rest-${mode}`);

    await row.hover();
    await expect(quick(page, "fugue")).toHaveCSS("opacity", "1");
    await shot(page, row, `fug122-row-hover-${mode}`);

    await quick(page, "fugue").hover();
    await expect(tip(page)).toContainText("New session in fugue");
    await settle(page);
    await shot(page, row, `fug122-row-tooltip-${mode}`);

    await open(page, mode, "&scenario=rootless");
    const disabledRow = rowOf(page, "base-doc");
    await disabledRow.hover();
    await quick(page, "base-doc").hover();
    await expect(tip(page)).toContainText("no source folder");
    await settle(page);
    await shot(page, disabledRow, `fug122-row-disabled-tooltip-${mode}`, 440);
  });
}

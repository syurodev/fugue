import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-267: the Files rail (a lazily loaded tree per root, ignored entries hidden or dimmed, a read-only root label)
// and Quick open (Ctrl+P, fuzzy search over every root, ignored files skipped). Opening a file puts it in the session's
// File slot as a tab, or focuses the tab it already has. The in-page host answers the three workspace reads.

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
const tabs = (page: Page) => page.locator('[data-part="file-tab"]');
const viewer = (page: Page, filePath: string) => page.locator(`[data-part="file-viewer"][data-path="${filePath}"]`);

async function open(page: Page, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?app-host=1&scenario=files&theme=${mode}`, { waitUntil: "networkidle" });
  // A session is the slot that receives files: open the first one, then switch the sidebar to Files.
  await sidebar(page).getByRole("treeitem").first().click();
  await page.getByRole("button", { name: /^Files/ }).click();
  await expect(tree(page)).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

async function shotOf(target: Locator, page: Page, name: string): Promise<void> {
  await settle(page);
  const file = path.join(SHOTS_DIR, `fug267-${name}.png`);
  await target.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(1_000);
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-267 ${mode}: the tree loads folders lazily, hides ignored entries, labels a read-only root and opens files as tabs`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    const listed: string[] = [];
    page.on("request", (req) => {
      if (req.url().endsWith("/ListWorkspaceDir")) listed.push(req.url());
    });
    await open(page, mode);

    // The selected workspace is open, each root is one tree, and the read-only root says so.
    await expect(row(page, "fugue")).toHaveAttribute("aria-expanded", "true");
    await expect(row(page, /^desktop/)).toBeVisible();
    await expect(row(page, /^reference/).locator('[data-part="read-only-label"]')).toHaveText("read-only");
    await expect(row(page, /^desktop/).locator('[data-part="read-only-label"]')).toHaveCount(0);
    // Ignored entries are hidden by default; folders come first.
    await expect(row(page, "src")).toBeVisible();
    await expect(row(page, "package.json")).toBeVisible();
    await expect(row(page, "node_modules")).toHaveCount(0);
    await expect(row(page, "dist")).toHaveCount(0);
    await expect(row(page, "build.log")).toHaveCount(0);
    // Only the root of each root is listed until a folder opens.
    await expect(row(page, "App.tsx")).toHaveCount(0);

    await row(page, "src").click();
    await row(page, "renderer").click();
    await expect(row(page, "App.tsx")).toBeVisible();
    await expect(row(page, "App.tsx")).toHaveAttribute("aria-level", "5");
    await shotOf(sidebar(page), page, `files-tree-${mode}`);

    // The toggle shows ignored entries, dimmed.
    await page.getByRole("button", { name: "Show ignored files" }).click();
    await expect(row(page, "node_modules")).toHaveAttribute("data-ignored", "true");
    await expect(row(page, "dist")).toBeVisible();
    await expect(row(page, "build.log")).toBeVisible();
    await expect(row(page, "package.json")).not.toHaveAttribute("data-ignored", "true");
    await shotOf(sidebar(page), page, `files-ignored-shown-${mode}`);
    await page.getByRole("button", { name: "Hide ignored files" }).click();
    await expect(row(page, "node_modules")).toHaveCount(0);

    // A click opens the file in the session's File slot; the same file again focuses its tab; another adds one.
    await row(page, "package.json").click();
    await expect(tabs(page)).toHaveCount(1);
    await row(page, "package.json").click();
    await expect(tabs(page)).toHaveCount(1);
    await row(page, "App.tsx").click();
    await expect(tabs(page)).toHaveCount(2);
    await expect(viewer(page, "src/renderer/App.tsx")).toBeVisible();

    // A file of the read-only root carries its absolute path; the keyboard opens it too.
    await row(page, /^reference/).focus();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(tabs(page)).toHaveCount(3);
    await expect(viewer(page, "/w/reference/glossary.md")).toBeVisible();

    // Arrows and Left climb and fold: Left on an open folder closes it.
    await row(page, "src").focus();
    await page.keyboard.press("ArrowLeft");
    await expect(row(page, "renderer")).toHaveCount(0);
    // A folder is listed once: reopening it does not ask the host again within the cache window.
    const before = listed.length;
    await page.keyboard.press("ArrowRight");
    await expect(row(page, "renderer")).toBeVisible();
    expect(listed.length).toBe(before);
    expect(errors).toEqual([]);
  });

  test(`FUG-267 ${mode}: Quick open ranks files across roots, skips ignored ones and opens to the side`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, mode);

    // Ctrl+P opens it from anywhere, and the button in the sidebar does too.
    await page.keyboard.press("Control+p");
    const dialog = page.getByRole("dialog");
    await expect(dialog).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    await page.locator('[data-part="quick-open-button"]').click();
    await expect(dialog).toBeVisible();

    const input = dialog.getByRole("combobox");
    await input.fill("app");
    const items = dialog.locator('[data-part="quick-open-item"]');
    await expect(items.filter({ hasText: "App.tsx" })).toHaveCount(1);
    await expect(items.filter({ hasText: "appMenu.ts" })).toHaveCount(1);
    await expect(dialog).not.toContainText("node_modules");
    await expect(dialog).not.toContainText("build.log");
    await shotOf(page.locator('[data-part="command-dialog"]'), page, `quick-open-${mode}`);

    // The empty query lists the shallowest files, from every root.
    await input.fill("");
    await expect(items.first()).toBeVisible();
    await expect(dialog).toContainText("glossary.md");
    await expect(dialog).toContainText("reference");

    // Enter opens the highlighted file as a tab; the palette closes.
    await input.fill("pack");
    await expect(items.first()).toContainText("package.json");
    await page.keyboard.press("Enter");
    await expect(dialog).toHaveCount(0);
    await expect(tabs(page)).toHaveCount(1);
    await expect(viewer(page, "package.json")).toBeVisible();

    // Ctrl+Enter opens it to the side, which here joins the same File slot; the same file focuses its tab.
    await page.keyboard.press("Control+p");
    await dialog.getByRole("combobox").fill("pack");
    await expect(items.first()).toContainText("package.json");
    await page.keyboard.press("Control+Enter");
    await expect(dialog).toHaveCount(0);
    await expect(tabs(page)).toHaveCount(1);
    expect(errors).toEqual([]);
  });
}

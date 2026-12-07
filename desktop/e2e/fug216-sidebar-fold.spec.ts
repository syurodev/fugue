import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-216: one workspace with 3 open and 25 closed sessions (one closed by vendor_exit). Open sessions are always
// listed, closed ones fold under `Closed · N`, the fold pages in 10 at a time, a filter ignores the folds, and the
// fold's state comes back after a reload.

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
const rows = (page: Page) => sidebar(page).locator('[data-part="sidebar-item"]');
const fold = (page: Page) => sidebar(page).getByRole("button", { name: /^Closed sessions, \d+$/ });

async function open(page: Page, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?app-host=1&scenario=fold&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(sidebar(page)).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

/** The sidebar alone, with the motion of the fold finished. */
async function shot(page: Page, name: string): Promise<void> {
  await settle(page);
  const file = path.join(SHOTS_DIR, `fug216-${name}.png`);
  await sidebar(page).screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(1_000);
}

const texts = (rowsLocator: Locator) => rowsLocator.allInnerTexts();

for (const mode of ["light", "dark"] as const) {
  test(`FUG-216 ${mode}: open sessions stay, closed ones fold, pages in, and the filter ignores the folds`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, mode);

    // The session closed by vendor_exit stays among the open ones until it is opened once.
    await expect(fold(page)).toHaveText("Closed · 24");
    await expect(fold(page)).toHaveAttribute("aria-expanded", "false");
    await expect(rows(page)).toHaveCount(4);
    const failed = rows(page).filter({ hasText: /closed · \d+d|closed · \d+h/ });
    await expect(failed).toHaveCount(1);
    await failed.click();
    await rows(page).filter({ hasText: "ready ·" }).first().click();
    await expect(fold(page)).toHaveText("Closed · 25");
    await expect(rows(page)).toHaveCount(3);

    // A closed row never reads "ready · closed"; an idle open row reads "ready · <age>".
    expect((await texts(rows(page))).join("\n")).toMatch(/ready · \d+h/);
    await shot(page, `collapsed-${mode}`);

    await fold(page).click();
    await expect(fold(page)).toHaveAttribute("aria-expanded", "true");
    await expect(rows(page)).toHaveCount(13);
    const more = sidebar(page).getByRole("button", { name: /^Show more/ });
    await expect(more).toBeVisible();
    const all = (await texts(rows(page))).join("\n");
    expect(all).not.toContain("ready · closed");
    expect(all).toMatch(/closed · \d+d/);
    await shot(page, `expanded-${mode}`);

    await more.click();
    await expect(rows(page)).toHaveCount(23);
    await more.click();
    await expect(rows(page)).toHaveCount(28);
    await expect(more).toHaveCount(0);

    // The fold's state comes back after a reload.
    await expect(fold(page)).toHaveAttribute("aria-expanded", "true");
    await page.evaluate(`globalThis.dispatchEvent(new Event("pagehide"))`);
    await page.reload({ waitUntil: "networkidle" });
    await expect(fold(page)).toHaveAttribute("aria-expanded", "true");
    // The error session was opened once, so it stays folded.
    await expect(fold(page)).toHaveText("Closed · 25");

    // A filter finds folded sessions and shows no fold.
    await sidebar(page).getByPlaceholder("Filter sessions...").fill("docs");
    await expect(fold(page)).toHaveCount(0);
    const found = await texts(rows(page));
    expect(found.length).toBeGreaterThanOrEqual(4);
    expect(found.every((t) => t.includes("docs"))).toBe(true);
    expect(found.some((t) => /closed · /.test(t))).toBe(true);
    await shot(page, `filtered-${mode}`);
    expect(errors).toEqual([]);
  });
}

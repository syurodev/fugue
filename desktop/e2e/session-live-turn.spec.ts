import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-167: hook rows and the live head of a running turn, with golden shots in light and dark.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

async function open(page: Page, scenario: string, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?session-preview=${scenario}&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

const shot = async (page: Page, name: string) => {
  // Rows open and close with a height transition and the list measures them as they change: shoot once it settles.
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
};

for (const mode of ["light", "dark"] as const) {
  test(`FUG-167 ${mode}: hook rows are quiet when they pass, danger when they fail, and open to plain output`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, "hooks", mode);
    const groups = page.locator('[data-part="work-group"]');
    await expect(groups).toHaveCount(2);

    // Four startup hooks of one turn fold into one line inside the group.
    await groups
      .nth(0)
      .getByRole("button", { name: /Worked/ })
      .click();
    await expect(groups.nth(0).getByRole("button", { name: "Ran 4 hooks" })).toBeVisible();

    await groups
      .nth(1)
      .getByRole("button", { name: /Worked/ })
      .click();
    const rows = groups.nth(1).locator('[data-part="hook-row"]');
    await expect(rows).toHaveCount(3);
    expect(await rows.evaluateAll((all) => all.map((r) => r.getAttribute("data-state")))).toEqual(["ok", "failed", "unknown"]);
    await expect(rows.nth(0)).toContainText("Hook");
    await expect(rows.nth(0)).toContainText("PostToolUse · Edit");
    await expect(rows.nth(0).getByRole("img", { name: "succeeded" })).toHaveText("✓");
    await expect(rows.nth(1)).toContainText("exit 2");
    await expect(rows.nth(1)).toHaveClass(/bg-danger-soft/);
    await expect(rows.nth(0)).not.toHaveClass(/bg-/);
    await expect(rows.nth(2).getByRole("img", { name: "no result" })).toHaveText("?");
    await shot(page, `fug167-hooks-${mode}`);

    // The output opens on demand and reads as plain text.
    await rows.nth(1).getByRole("button").click();
    await expect(rows.nth(1)).toContainText("blocked: rm -rf is not allowed here");
    await expect(rows.nth(1)).toContainText("PreToolUse · error · exit 2");
    await expect(rows.nth(1).locator('a, [data-part="markdown"]')).toHaveCount(0);
    await shot(page, `fug167-hook-output-${mode}`);
    expect(errors).toEqual([]);
  });

  test(`FUG-167 ${mode}: a queued turn reads Queued…`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, "live-queued", mode);
    const live = page.locator('[data-part="live-turn"]');
    await expect(live.locator('[data-slot="trace-title"]')).toHaveText("Queued…");
    await expect(live.getByRole("button", { name: "Cancel queued prompt" })).toBeVisible();
    await shot(page, `fug167-live-queued-${mode}`);
    expect(errors).toEqual([]);
  });

  test(`FUG-167 ${mode}: a requesting turn reads Requesting… with the thinking tokens`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, "live-requesting", mode);
    const live = page.locator('[data-part="live-turn"]');
    await expect(live).toContainText("Requesting…");
    await expect(live).toContainText("1,284 thinking tokens");
    await shot(page, `fug167-live-requesting-${mode}`);
    expect(errors).toEqual([]);
  });
}

import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-238: a subagent row says it is running, in the background or finished; each subagent keeps its own tally; the composer says how
// many agents run in the background and scrolls to them; Stop reaches the task id.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

async function open(page: Page, scene: string, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1000, height: 640 });
  await page.goto(`${server.url}/?session-preview=subagents-${scene}&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

async function shot(page: Page, name: string, mode: string): Promise<void> {
  await settle(page);
  await page.screenshot({ path: path.join(SHOTS_DIR, `fug238-${name}-${mode}.png`) });
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-238 ${mode}: a foreground subagent runs with its tally and both controls`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, "foreground", mode);

    const row = page.locator('[data-part="tool-row"][data-verb="subagent"]');
    await expect(row).toContainText("Running subagent");
    await expect(row).toContainText("Review the guard change for gaps");
    await expect(row.getByText("3 steps", { exact: true })).toBeVisible();
    await expect(row.getByRole("button", { name: "Send task to background" })).toBeVisible();
    await expect(row.getByRole("button", { name: "Stop task" })).toBeVisible();
    await expect(page.locator('[data-part="background-agents"]')).toHaveCount(0);
    await shot(page, "subagent-foreground", mode);
    expect(errors).toEqual([]);
  });

  test(`FUG-238 ${mode}: a background subagent shows its state, its tally and the composer indicator`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, "background", mode);

    const row = page.locator('[data-part="tool-row"][data-verb="subagent"]');
    await expect(row.locator('[data-part="row-result"]')).toHaveText("Running in background · 12 steps · 3m 2s · Bash");
    await expect(row.getByRole("button", { name: "Stop task" })).toBeVisible();
    await expect(row.getByRole("button", { name: "Send task to background" })).toHaveCount(0);
    const indicator = page.locator('[data-part="background-agents"]');
    await expect(indicator).toContainText("1 agent running in background");
    await shot(page, "subagent-background", mode);
    expect(errors).toEqual([]);
  });

  test(`FUG-238 ${mode}: two subagents in parallel keep their own tally`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, "parallel", mode);

    const results = page.locator('[data-part="tool-row"][data-verb="subagent"] [data-part="row-result"]');
    await expect(results).toHaveCount(2);
    await expect(results.nth(0)).toHaveText("Running in background · 12 steps · 3m 2s · Bash");
    await expect(results.nth(1)).toHaveText("Running in background · 4 steps · 41s · Grep");
    const indicator = page.locator('[data-part="background-agents"]');
    await expect(indicator).toContainText("2 agents running in background");
    // The indicator scrolls to the first agent; the click must not throw or move the composer.
    await indicator.getByRole("button").click();
    await shot(page, "subagent-parallel", mode);
    expect(errors).toEqual([]);
  });

  test(`FUG-238 ${mode}: finished, failed and stopped subagents end the row and keep the report`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, "finished", mode);

    await expect(page.locator('[data-part="background-agents"]')).toHaveCount(0);
    const group = page.locator('[data-part="work-group"]');
    await group.getByRole("button", { name: /Worked for/ }).press("Enter");
    const results = page.locator('[data-part="tool-row"][data-verb="subagent"] [data-part="row-result"]');
    await expect(results).toHaveCount(3);
    await expect(results.nth(0)).toHaveText("Finished · 7 steps · 1m 33s");
    await expect(results.nth(1)).toHaveText("Failed · 2 steps · 8s");
    await expect(results.nth(2)).toHaveText("Stopped · 1 step · 3s");
    await expect(page.getByRole("button", { name: "Stop task" })).toHaveCount(0);
    // The finished subagent opens to its report.
    const first = page.locator('[data-part="tool-row"][data-verb="subagent"]').first();
    await first.getByRole("button").first().press("Enter");
    await expect(first).toContainText("Found two callers of the old name");
    await shot(page, "subagent-finished", mode);
    expect(errors).toEqual([]);
  });
}

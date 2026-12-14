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
    const headerBtn = page.locator('[data-part="composer-subagents-button"]');
    await expect(headerBtn).toHaveAttribute("aria-label", "1 running subagent, 1 total. Open subagents");
    await expect(headerBtn.locator('[data-slot="avatar"]')).toHaveCount(1);
    await expect(headerBtn.locator('[data-slot="avatar-badge"]')).toHaveCount(1);
    await shot(page, "subagent-foreground", mode);
    expect(errors).toEqual([]);
  });

  test(`FUG-238 ${mode}: a background subagent shows its state, its tally and the composer header button`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, "background", mode);

    const row = page.locator('[data-part="tool-row"][data-verb="subagent"]');
    await expect(row.locator('[data-part="row-result"]')).toHaveText("In background · 12 steps · 3m 2s · Bash");
    await expect(row.getByRole("button", { name: "Stop task" })).toBeVisible();
    await expect(row.getByRole("button", { name: "Send task to background" })).toHaveCount(0);
    const headerBtn = page.locator('[data-part="composer-subagents-button"]');
    await expect(headerBtn).toHaveAttribute("aria-label", "1 running subagent, 1 total. Open subagents");
    await expect(headerBtn.locator('[data-slot="avatar"]')).toHaveCount(1);
    await expect(headerBtn.locator('[data-slot="avatar-badge"]')).toHaveCount(1);
    await shot(page, "subagent-background", mode);
    expect(errors).toEqual([]);
  });

  test(`FUG-238 ${mode}: two subagents in parallel keep their own tally and open the subagents slot`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, "parallel", mode);

    const results = page.locator('[data-part="tool-row"][data-verb="subagent"] [data-part="row-result"]');
    await expect(results).toHaveCount(2);
    await expect(results.nth(0)).toHaveText("In background · 12 steps · 3m 2s · Bash");
    await expect(results.nth(1)).toHaveText("In background · 4 steps · 41s · Grep");
    const headerBtn = page.locator('[data-part="composer-subagents-button"]');
    await expect(headerBtn).toHaveAttribute("aria-label", "2 running subagents, 2 total. Open subagents");
    await expect(headerBtn.locator('[data-slot="avatar"]')).toHaveCount(2);
    await expect(headerBtn.locator('[data-slot="avatar-badge"]')).toHaveCount(2);
    await expect(headerBtn.locator('[data-slot="avatar-group-count"]')).toHaveCount(0);
    await headerBtn.click();
    const opened = await page.evaluate(
      () => (globalThis as unknown as { __fuguePreview?: { opened: { in: string; pane: { kind: string } }[] } }).__fuguePreview?.opened ?? [],
    );
    expect(opened.some((o) => o.in === "new" && o.pane.kind === "subagents")).toBe(true);
    await shot(page, "subagent-parallel", mode);
    expect(errors).toEqual([]);
  });

  test(`FUG-238 ${mode}: finished, failed and stopped subagents end the row and keep the report`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, "finished", mode);

    const headerBtn = page.locator('[data-part="composer-subagents-button"]');
    await expect(headerBtn).toHaveAttribute("aria-label", "3 subagents, 1 failed. Open subagents");
    await expect(headerBtn.locator('[data-slot="avatar"]')).toHaveCount(3);
    await expect(headerBtn.locator('[data-slot="avatar-badge"]')).toHaveCount(1);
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

  test(`FUG-238 ${mode}: subagents slot lists all runs and drills into a subagent transcript`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await page.setViewportSize({ width: 640, height: 640 });
    await page.goto(`${server.url}/?session-preview=subagents-finished&slot=subagents&theme=${mode}`, { waitUntil: "networkidle" });
    await page.evaluate(async () => {
      await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
    });

    const rows = page.locator('[data-part="subagent-list-row"]');
    await expect(rows).toHaveCount(3);
    await shot(page, "subagents-slot-list", mode);

    await rows.filter({ hasText: "Finished" }).click();
    const detail = page.locator('[data-part="subagent-transcript"]');
    await expect(detail).toBeVisible();
    const steps = detail.locator('[data-part="subagent-steps"]');
    await expect(steps).toBeVisible();
    await steps.getByRole("button", { name: "Thought" }).click();
    await expect(detail).toContainText("Searching claude adapter for legacy Task tool references.");
    await expect(detail.locator('[data-part="subagent-message"]')).toContainText("only inbound_test.go and normalize_test.go");
    await expect(detail).toContainText("Found two callers of the old name");
    // The header ends in an icon, not a text badge: a finished run shows a check with its label as the name.
    await expect(detail.locator('[data-part="subagent-status"]')).toHaveAttribute("aria-label", "Finished");
    await expect(detail.locator('[data-part="subagent-stop"]')).toHaveCount(0);
    await shot(page, "subagents-slot-detail", mode);

    await page.locator('[data-part="subagent-back-button"]').click();
    await expect(rows).toHaveCount(3);
    expect(errors).toEqual([]);
  });
}

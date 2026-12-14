import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-329: a running subagent says which step it is on. A Now bar pinned under the header (spinner, the running
// command on one truncated line, `Jump to step` in Events), a marked running row in Events, the live dots when no
// step runs, and the same step on the second line of the Subagents list.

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

const RUNNING = "go test ./internal/vendoradapter/claude/...";

async function openSubagents(page: Page, scenario: string, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1500, height: 800 });
  await page.goto(`${server.url}/?app-frame=1&app-frame-scenario=${scenario}&theme=${mode}&preset=1-up`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  const session = page.locator('[data-part="slot-host"]').filter({ has: page.getByRole("log", { name: "Session transcript" }) });
  await session.locator('[data-part="composer-subagents-button"]').click();
}

async function openDetail(page: Page, scenario: string, mode: string): Promise<void> {
  await openSubagents(page, scenario, mode);
  await page.locator('[data-part="subagent-list-row"]').first().click();
  await expect(page.locator('[data-part="subagent-transcript"]')).toBeVisible();
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-329 ${mode}: the Now bar names the running step, Jump to step finds its marked row`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    await openDetail(page, "subagents-long", mode);

    const bar = page.locator('[data-part="subagent-now-bar"]');
    await expect(bar).toBeVisible();
    const status = bar.getByRole("status");
    await expect(status).toHaveAttribute("aria-live", "polite");
    await expect(status).toContainText("Running");
    await expect(status).toContainText(RUNNING);
    await expect(bar.locator('[data-part="now-more"]')).toHaveCount(0);
    // Outside the scrolling area: it sits between the header and the content, and does not move with the list.
    const events = page.locator('[data-part="subagent-events"]');
    const barTop = (await bar.boundingBox())?.y ?? 0;
    const row = events.locator('[data-part="tool-row"][data-step-running="true"]');
    await expect(row).toHaveCount(1);
    await expect(row).toContainText(RUNNING);
    // Exactly one marked row, and the finished ones are not.
    await expect(events.locator('[data-part="tool-row"]:not([data-step-running])').first()).toBeVisible();

    await bar.getByRole("button", { name: "Jump to step" }).click();
    await expect(row).toHaveAttribute("data-flash", "true");
    await expect(row).toBeInViewport();
    expect((await bar.boundingBox())?.y).toBe(barTop);
    // The flash lets go by itself; the marked row stays marked.
    await expect(row).not.toHaveAttribute("data-flash", "true", { timeout: 3000 });
    await expect(row).toHaveAttribute("data-step-running", "true");
    await expect(events.locator('[data-part="live-dots"]')).toHaveCount(0);
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug329-now-bar-events-${mode}.png`) });

    // Transcript view: the same bar above the log; no Jump button in a virtual list.
    await page.getByRole("group", { name: "Subagent view" }).getByRole("button", { name: "Transcript" }).click();
    await expect(page.getByRole("log", { name: "Subagent transcript" })).toBeVisible();
    await expect(bar).toBeVisible();
    await expect(bar.getByRole("status")).toContainText(RUNNING);
    await expect(bar.getByRole("button", { name: "Jump to step" })).toHaveCount(0);
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug329-now-bar-transcript-${mode}.png`) });
    expect(errors).toEqual([]);
  });

  test(`FUG-329 ${mode}: with no running step the bar says Thinking… and the list ends in live dots`, async ({ page }) => {
    await openDetail(page, "subagents-idle", mode);
    const bar = page.locator('[data-part="subagent-now-bar"]');
    await expect(bar.getByRole("status")).toHaveText("Thinking…");
    await expect(bar.getByRole("button", { name: "Jump to step" })).toHaveCount(0);
    const events = page.locator('[data-part="subagent-events"]');
    await expect(events.locator('[data-part="tool-row"][data-step-running]')).toHaveCount(0);
    const dots = events.locator('[data-part="live-dots"]');
    await dots.scrollIntoViewIfNeeded();
    await expect(dots).toBeInViewport();
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug329-now-bar-thinking-${mode}.png`) });
  });

  test(`FUG-329 ${mode}: a step that waits for approval is named in the bar, in the warning tone`, async ({ page }) => {
    await openDetail(page, "subagents-approval", mode);
    const bar = page.locator('[data-part="subagent-now-bar"]');
    await expect(bar.getByRole("status")).toHaveText("Waiting for approval git push origin main");
    await expect(bar.locator('[class*="text-status-warning"]').first()).toBeVisible();
    const events = page.locator('[data-part="subagent-events"]');
    const row = events.locator('[data-part="tool-row"][data-state="waiting"]');
    await expect(row).toHaveCount(1);
    await expect(events.locator('[data-part="live-dots"]')).toHaveCount(0);
    await bar.getByRole("button", { name: "Jump to step" }).click();
    await expect(row).toBeInViewport();
    await expect(row).not.toHaveAttribute("data-flash", "true", { timeout: 3000 });
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug329-now-bar-approval-${mode}.png`) });
  });

  test(`FUG-329 ${mode}: the Subagents list shows the running step on the second line`, async ({ page }) => {
    await openSubagents(page, "subagents-long", mode);
    const row = page.locator('[data-part="subagent-list-row"]').first();
    await expect(row).toContainText(`Running ${RUNNING}`);
    await expect(row).not.toContainText("steps");
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug329-subagent-list-${mode}.png`) });
  });
}

for (const width of [320, 280] as const) {
  test(`FUG-329: at ${width}px the bar does not overflow and Jump to step stays reachable`, async ({ page }) => {
    await page.setViewportSize({ width, height: 640 });
    await page.goto(`${server.url}/?session-preview=subagents-long&slot=subagents&theme=light`, { waitUntil: "networkidle" });
    await page.evaluate(async () => {
      await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
    });
    await page.locator('[data-part="subagent-list-row"]').first().click();
    const card = page.locator('[data-part="subagent-now-bar"] > div > div');
    await expect(card).toBeVisible();
    const fits = await card.evaluate((el) => el.scrollWidth <= el.clientWidth);
    expect(fits).toBe(true);
    const jump = page.getByRole("button", { name: "Jump to step" });
    await expect(jump).toBeVisible();
    const [c, j] = [await card.boundingBox(), await jump.boundingBox()];
    expect((j?.x ?? 0) + (j?.width ?? 0)).toBeLessThanOrEqual((c?.x ?? 0) + (c?.width ?? 0) + 0.5);
    await jump.click();
    await expect(page.locator('[data-step-running="true"]')).toBeInViewport();
    if (width === 280) {
      await settle(page);
      await page.screenshot({ path: path.join(SHOTS_DIR, "fug329-now-bar-narrow-280-light.png") });
    }
  });
}

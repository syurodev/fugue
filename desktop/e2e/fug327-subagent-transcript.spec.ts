import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-327: the Subagents slot detail has an Events / Transcript switch. Events is today's view and the default;
// Transcript is the main transcript's presentation of the run (prompt bubble, collapsed work groups, messages) in a
// virtual log that follows the tail while the run works and offers Jump to latest once the user scrolls up.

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

async function openDetail(page: Page, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1500, height: 800 });
  await page.goto(`${server.url}/?app-frame=1&app-frame-scenario=subagents-long&theme=${mode}&preset=1-up`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  const session = page.locator('[data-part="slot-host"]').filter({ has: page.getByRole("log", { name: "Session transcript" }) });
  await session.locator('[data-part="composer-subagents-button"]').click();
  await page.locator('[data-part="subagent-list-row"]').first().click();
  await expect(page.locator('[data-part="subagent-transcript"]')).toBeVisible();
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-327 ${mode}: Events is the default, Transcript follows the tail and offers Jump to latest`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    await openDetail(page, mode);

    const group = page.getByRole("group", { name: "Subagent view" });
    await expect(group).toBeVisible();
    const events = group.getByRole("button", { name: "Events" });
    const transcript = group.getByRole("button", { name: "Transcript" });
    await expect(events).toHaveAttribute("aria-pressed", "true");
    await expect(transcript).toHaveAttribute("aria-pressed", "false");
    // A joined segmented control: the outer corners are round, the inner ones square.
    const radii = (loc: typeof events) =>
      loc.evaluate((el) => {
        const w = globalThis as unknown as { getComputedStyle(e: unknown): Record<string, string> };
        const c = w.getComputedStyle(el);
        return [c.borderTopLeftRadius, c.borderBottomLeftRadius, c.borderTopRightRadius, c.borderBottomRightRadius].map((v) => Number.parseFloat(v ?? "0"));
      });
    const [eTl, eBl, eTr, eBr] = await radii(events);
    expect(eTl).toBeGreaterThan(0);
    expect(eBl).toBeGreaterThan(0);
    expect(eTr).toBe(0);
    expect(eBr).toBe(0);
    const [tTl, tBl, tTr, tBr] = await radii(transcript);
    expect(tTl).toBe(0);
    expect(tBl).toBe(0);
    expect(tTr).toBeGreaterThan(0);
    expect(tBr).toBeGreaterThan(0);
    await expect(page.locator('[data-part="subagent-events"]')).toBeVisible();
    await expect(page.getByRole("log", { name: "Subagent transcript" })).toHaveCount(0);
    // No text badge: the header ends in an icon whose label is its name (this frame has no task control, so a status icon).
    const detail = page.locator('[data-part="subagent-transcript"]');
    await expect(detail.locator('[data-part="subagent-status"]')).toHaveAttribute("aria-label", "In background");
    await expect(detail.getByText("In background", { exact: true })).toHaveCount(0);
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug327-subagent-events-${mode}.png`) });

    // Keyboard: the switch keeps focus when the view changes.
    await transcript.focus();
    await page.keyboard.press("Space");
    const log = page.getByRole("log", { name: "Subagent transcript" });
    await expect(log).toBeVisible();
    await expect(log).toHaveAttribute("aria-live", "off");
    await expect(transcript).toHaveAttribute("aria-pressed", "true");
    await expect(transcript).toBeFocused();
    await expect(page.locator('[data-part="subagent-events"]')).toHaveCount(0);
    // The prompt is a user bubble with the model line under it; the work is one collapsed group; the run still works.
    await expect(log.locator('[data-part="user-message"]')).toBeVisible();
    await expect(log.locator('[data-part="subagent-model"]')).toHaveText("Model Sonnet 5.5");
    await expect(log.locator('[data-part="live-dots"]')).toBeVisible();
    await expect(page.locator('[data-part="virtual-list-jump"]')).toHaveCount(0);
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug327-subagent-transcript-${mode}.png`) });

    // Scrolling up stops the follow and offers the way back. At the top the first group is closed and the group
    // with the failed call says so in its header and is open by itself.
    await log.evaluate((el) => {
      el.scrollTop = 0;
    });
    const jump = page.locator('[data-part="virtual-list-jump"]');
    await expect(jump).toBeVisible();
    await expect(jump).toHaveText("Jump to latest");
    const groups = log.locator('[data-part="work-group"]');
    const failed = groups.filter({ hasText: "1 failed" });
    await expect(failed).toHaveCount(1);
    await expect(failed.locator('[data-part="tool-row"][data-state="failed"]')).toBeVisible();
    await expect(groups.first()).not.toContainText("failed");
    await expect(groups.first().locator('[data-part="tool-row"]')).toHaveCount(0);
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug327-subagent-jump-${mode}.png`) });

    // A clean group opens to its steps when asked.
    await groups.first().getByRole("button").first().click();
    await expect(groups.first().locator('[data-part="tool-row"]').first()).toBeVisible();
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug327-subagent-transcript-open-${mode}.png`) });

    await jump.click();
    await expect(jump).toHaveCount(0);
    await expect(log.locator('[data-part="live-dots"]')).toBeInViewport();

    // Back to Events: the same run, today's view.
    await events.click();
    await expect(page.locator('[data-part="subagent-events"]')).toBeVisible();
    await expect(page.getByRole("heading", { name: /Find every caller|general-purpose/ })).toBeVisible();
    expect(errors).toEqual([]);
  });
}

test("FUG-327: a run of 500 children opens in the Transcript view as a window of rows", async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 1500, height: 800 });
  await page.goto(`${server.url}/?app-frame=1&app-frame-scenario=subagents-huge&theme=light&preset=1-up`, { waitUntil: "networkidle" });
  const session = page.locator('[data-part="slot-host"]').filter({ has: page.getByRole("log", { name: "Session transcript" }) });
  await session.locator('[data-part="composer-subagents-button"]').click();
  await page.locator('[data-part="subagent-list-row"]').first().click();
  const switchTo = page.getByRole("group", { name: "Subagent view" }).getByRole("button", { name: "Transcript" });
  const opened = await page.evaluate(async () => {
    const w = globalThis as unknown as {
      document: { querySelectorAll(s: string): ArrayLike<{ click(): void }> };
      requestAnimationFrame(cb: () => void): number;
    };
    const t0 = performance.now();
    for (const b of Array.from(w.document.querySelectorAll('[data-part="subagent-view-transcript"]'))) b.click();
    await new Promise<void>((r) => w.requestAnimationFrame(() => w.requestAnimationFrame(() => r())));
    return performance.now() - t0;
  });
  await expect(switchTo).toHaveAttribute("aria-pressed", "true");
  const log = page.getByRole("log", { name: "Subagent transcript" });
  await expect(log).toBeVisible();
  // Only the rows near the viewport exist, however many children the run has.
  const drawn = await log.locator("[data-index]").count();
  expect(drawn).toBeGreaterThan(0);
  expect(drawn).toBeLessThan(60);
  testInfo.annotations.push({ type: "perf", description: `500 children: Events to Transcript in ${opened.toFixed(0)} ms, ${drawn} rows drawn` });
  console.info(`FUG-327 500 children: switch to Transcript ${opened.toFixed(0)} ms (two frames), ${drawn} rows in the DOM`);
});

for (const mode of ["light", "dark"] as const) {
  test(`FUG-327 ${mode}: a running subagent in a narrow slot ends its header in an icon-only Stop button`, async ({ page }) => {
    await page.setViewportSize({ width: 640, height: 640 });
    await page.goto(`${server.url}/?session-preview=subagents-long&slot=subagents&theme=${mode}`, { waitUntil: "networkidle" });
    await page.evaluate(async () => {
      await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
    });
    await page.locator('[data-part="subagent-list-row"]').first().click();
    const detail = page.locator('[data-part="subagent-transcript"]');
    const stop = detail.getByRole("button", { name: "Stop subagent" });
    await expect(stop).toBeVisible();
    await expect(stop).toHaveText("");
    await expect(detail.locator('[data-part="subagent-status"]')).toHaveCount(0);
    // The title truncates; the switch and the icon stay on the title row.
    const rowTop = async (loc: typeof stop) => Math.round((await loc.boundingBox())?.y ?? -1);
    const title = detail.getByRole("heading", { level: 3 });
    expect(Math.abs((await rowTop(title)) - (await rowTop(stop)))).toBeLessThan(12);
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug327-subagent-stop-narrow-${mode}.png`) });
  });
}

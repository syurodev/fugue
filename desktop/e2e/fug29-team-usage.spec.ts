import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-29: usage on each agent card and in the Tree tab's summary bar, against the team budget and the account quota,
// with the warning state near the limits. The preview host in src/renderer/preview/teamPreview.tsx serves scene=usage.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

async function open(page: Page, theme: "light" | "dark") {
  await page.goto(`${server.url}/?team-preview=1&scene=usage&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.locator('[data-part="team-board"]')).toBeVisible();
}

async function shot(page: Page, name: string) {
  await page.waitForFunction(() => {
    const doc = (globalThis as unknown as { document: { querySelector: (s: string) => unknown } }).document;
    return doc.querySelector("[data-starting-style]") === null && doc.querySelector("[data-ending-style]") === null;
  });
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

const card = (page: Page, id: string) => page.locator(`[data-part="agent-card"][data-task$=".${id}"]`);
const summary = (page: Page) => page.locator('[data-part="tree-summary"]');

for (const theme of ["light", "dark"] as const) {
  test(`team usage (${theme}): agent usage, budget and quota counters, and the warning states`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
    const page = await context.newPage();
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });
    await open(page, theme);

    // The budget is 5 agents and 15 minutes: 4 agents and 12 minutes are near it, which is a warning badge.
    const agents = summary(page).locator('[data-part="budget-meter"][data-kind="agents"]');
    await expect(agents).toHaveText("4 / 5 agents · 1 running");
    await expect(agents).toHaveAttribute("data-level", "near");
    const time = summary(page).locator('[data-part="budget-meter"][data-kind="time"]');
    await expect(time).toHaveText("12m / 15m elapsed");
    await expect(time).toHaveAttribute("data-level", "near");

    // The team's tokens and cost, then one quota meter per vendor the agents run on, read from the accounts topic.
    await expect(summary(page).locator('[data-part="usage-total"]')).toHaveText("213.6K tokens · $1.11");
    await expect(summary(page).locator('[data-part="quota-meter"][data-vendor="claude"]')).toHaveAttribute("data-level", "near");
    await expect(summary(page).locator('[data-part="quota-meter"][data-vendor="claude"]')).toHaveText("claude quota 72%");
    await expect(summary(page).locator('[data-part="quota-meter"][data-vendor="codex"]')).toHaveAttribute("data-level", "over");

    // Every card with usage shows it; the one on the codex account (past its gate) is tinted as over the limit.
    await expect(card(page, "backend").locator('[data-part="agent-usage"]')).toHaveText("60.2K tokens$0.27");
    await expect(card(page, "backend").locator('[data-part="agent-usage"]')).toHaveAttribute("data-level", "near");
    await expect(card(page, "tests").locator('[data-part="agent-usage"]')).toHaveAttribute("data-level", "over");
    await shot(page, `team-usage-${theme}-100`);

    // A usage signal from the host refreshes the board without any polling: only the reporting agent changes.
    const before = await card(page, "frontend").locator('[data-part="agent-usage"]').textContent();
    await page.evaluate(() => (globalThis as unknown as { __teamPreviewUsage: { bump: () => void } }).__teamPreviewUsage.bump());
    await expect(card(page, "backend").locator('[data-part="agent-usage"]')).toHaveText("70.4K tokens$0.38");
    await expect(card(page, "frontend").locator('[data-part="agent-usage"]')).toHaveText(before ?? "");
    expect(errors).toEqual([]);
    await context.close();
  });
}

import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-258: in the real App Frame (the real slot reducer), clicking a row in the Subagents slot opens that run's transcript in the same
// slot. The lead session is open in another slot with the same sessionId; the reducer used to only focus it.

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

async function open(page: Page, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1500, height: 800 });
  await page.goto(`${server.url}/?app-frame=1&app-frame-scenario=subagents-parallel&theme=${mode}&preset=1-up`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-258 ${mode}: a subagent row opens its transcript in the Subagents slot while the lead session stays open`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    await open(page, mode);

    const session = page.locator('[data-part="slot-host"]').filter({ has: page.getByRole("log", { name: "Session transcript" }) });
    await expect(session.getByRole("log", { name: "Session transcript" })).toBeVisible();
    await session.locator('[data-part="composer-subagents-button"]').click();

    const list = page.locator('[data-part="subagent-list"]');
    await expect(list).toBeVisible();
    const row = page.locator('[data-part="subagent-list-row"]').first();
    await expect(row).toBeVisible();
    const title = ((await row.locator("span").first().textContent()) ?? "").trim();
    expect(title).not.toBe("");

    await row.click();

    const transcript = page.locator('[data-part="subagent-transcript"]');
    await expect(transcript).toBeVisible();
    await expect(transcript.getByRole("heading", { name: title })).toBeVisible();
    await expect(page.locator('[data-part="subagent-list"]')).toHaveCount(0);
    // The lead session slot still shows its own transcript, in its own slot.
    await expect(session.getByRole("log", { name: "Session transcript" })).toBeVisible();
    await expect(session.locator('[data-part="subagent-transcript"]')).toHaveCount(0);

    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug258-subagent-open-${mode}.png`) });

    await page.locator('[data-part="subagent-back-button"]').click();
    await expect(page.locator('[data-part="subagent-list"]')).toBeVisible();
    await expect(page.locator('[data-part="subagent-transcript"]')).toHaveCount(0);
    expect(errors).toEqual([]);
  });
}

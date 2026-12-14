import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-326: the composer header's Subagents button is an avatar group (3 avatars, then a +N circle) with no text.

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

async function open(page: Page, scenario: string, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1100, height: 800 });
  await page.goto(`${server.url}/?app-frame=1&app-frame-scenario=subagents-${scenario}&theme=${mode}&preset=1-up`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

const CASES = [
  { scenario: "one", label: "1 run", avatars: 1, overflow: null, dots: 0, tooltip: "1 total", label2: "1 subagent. Open subagents" },
  {
    scenario: "three",
    label: "3 runs, one running",
    avatars: 3,
    overflow: null,
    dots: 1,
    tooltip: "1 running, 3 total",
    label2: "1 running subagent, 3 total. Open subagents",
  },
  {
    scenario: "many",
    label: "12 runs, one failed",
    avatars: 3,
    overflow: "+9",
    dots: 1,
    tooltip: "12 total, 1 failed",
    label2: "12 subagents, 1 failed. Open subagents",
  },
] as const;

for (const mode of ["light", "dark"] as const) {
  for (const c of CASES) {
    test(`FUG-326 ${mode}: ${c.label}`, async ({ page }) => {
      const errors: string[] = [];
      page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
      await open(page, c.scenario, mode);

      const button = page.locator('[data-part="composer-subagents-button"]');
      await expect(button).toBeVisible();
      await expect(button.locator('[data-slot="avatar"]')).toHaveCount(c.avatars);
      await expect(button.locator('[data-slot="avatar-badge"]')).toHaveCount(c.dots);
      if (c.overflow) await expect(button.locator('[data-slot="avatar-group-count"]')).toHaveText(c.overflow);
      else await expect(button.locator('[data-slot="avatar-group-count"]')).toHaveCount(0);
      await expect(button).toHaveAttribute("aria-label", c.label2);
      expect(((await button.getAttribute("title")) ?? "").length).toBe(0);
      expect((await button.boundingBox())?.height ?? 0).toBeGreaterThanOrEqual(24);

      await button.hover();
      await expect(page.locator(".z-tooltip")).toContainText(c.tooltip);
      await page.mouse.move(0, 0);
      await expect(page.locator(".z-tooltip")).toHaveCount(0);

      await settle(page);
      await page.locator('[data-part="composer-tray"]').screenshot({ path: path.join(SHOTS_DIR, `fug326-subagents-avatar-group-${c.scenario}-${mode}.png`) });
      await button.click();
      await expect(page.locator('[data-part="subagent-list"]')).toBeVisible();
      expect(errors).toEqual([]);
    });
  }
}

test("FUG-326: keyboard focus shows the tooltip and Enter opens the Subagents slot", async ({ page }) => {
  await open(page, "many", "light");
  const button = page.locator('[data-part="composer-subagents-button"]');
  await page.locator('[data-part="composer-subagents-button"]').evaluate((el) => (el as unknown as { focus(o: object): void }).focus({ focusVisible: true }));
  await expect(button).toBeFocused();
  await expect(page.locator(".z-tooltip")).toContainText("12 total, 1 failed");
  await settle(page);
  const tray = await page.locator('[data-part="composer-tray"]').boundingBox();
  if (!tray) throw new Error("composer tray has no box");
  await page.screenshot({ path: path.join(SHOTS_DIR, "fug326-subagents-avatar-group-focus-light.png"), clip: { ...tray, height: tray.height + 24 } });
  await page.keyboard.press("Enter");
  await expect(page.locator('[data-part="subagent-list"]')).toBeVisible();
});

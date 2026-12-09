import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// DA-E21, DA-E22, DA-E24, DA-E25 (FUG-143): the draft session's composer under the strict CSP.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

type Preview = { host: { starts(): number }; opened: { in: string; pane: { sessionId?: string } }[] };
const preview = (page: Page) => page.evaluate(() => (globalThis as unknown as { __fuguePreview: Preview }).__fuguePreview.host.starts());

async function openDraft(page: Page, mode: string, zoom: number): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  await page.setViewportSize({ width: Math.round(1280 / (zoom / 100)), height: Math.round(900 / (zoom / 100)) });
  await page.goto(`${server.url}/?session-preview=draft&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("draft-empty-state")).toBeVisible();
  await expect(page.locator('[data-part="composer-chip-row"]')).toContainText("claude-sonnet-4-6");
  return errors;
}

/** Waits for a popup's open transition to end, so a shot never catches it half faded. */
const settled = (popup: Locator) => expect(popup).toHaveCSS("opacity", "1");

const shot = async (page: Page, name: string) => {
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
};

for (const mode of ["light", "dark"] as const) {
  for (const zoom of [100, 125]) {
    test(`DA-E22 ${mode} ${zoom}%: the draft with its chip row, one line, and the focus in the prompt`, async ({ page }) => {
      const errors = await openDraft(page, mode, zoom);
      await expect(page.getByPlaceholder("Message Fugue, / for commands")).toBeFocused();
      const row = page.locator('[data-part="composer-chip-row"]');
      const heights = await row.locator("button").evaluateAll((els) => els.map((el) => Math.round(el.getBoundingClientRect().top)));
      expect(new Set(heights).size).toBe(1);
      // Model chip, permission chip right after it, then the workspace chip.
      await expect(row.locator("button")).toHaveCount(3);
      await expect(row.locator("button").nth(1)).toContainText("Vendor default");
      await expect(row.locator("button").nth(2)).toContainText("fugue");
      expect(await preview(page)).toBe(0);
      await shot(page, `da-e22-draft-${mode}-${zoom}`);
      expect(errors).toEqual([]);
    });

    test(`DA-E24 ${mode} ${zoom}%: the model menu with search, grouped by vendor, with a vendor that is not installed`, async ({ page }) => {
      const errors = await openDraft(page, mode, zoom);
      await page.locator('[data-part="composer-chip-row"] button').first().click();
      const menu = page.locator('[data-part="model-menu"]');
      await expect(menu).toBeVisible();
      const tabs = menu.locator('[data-part="model-vendor-tabs"]');
      await expect(tabs.getByRole("tab")).toHaveCount(3);
      await tabs.getByRole("tab", { name: "Antigravity" }).click();
      await expect(menu.getByRole("group", { name: "Antigravity" })).toContainText("Not installed");
      await tabs.getByRole("tab", { name: "Codex" }).click();
      await expect(menu.getByRole("group", { name: "Codex" })).toContainText("gpt-5.2-codex");
      // Search filters across vendors without regard to case.
      await menu.getByPlaceholder("Search models").fill("GPT");
      await expect(menu.getByRole("button", { name: "gpt-5.2", exact: true })).toBeVisible();
      await expect(menu.getByRole("button", { name: "claude-opus-4-7" })).toHaveCount(0);
      await menu.getByPlaceholder("Search models").fill("");
      await tabs.getByRole("tab", { name: "Claude" }).click();
      await expect(menu.getByRole("button", { name: /claude-sonnet-4-6/ }).last()).toHaveAttribute("aria-pressed", "true");
      await settled(page.locator('[role="dialog"]'));
      // One Default row per vendor: Claude's own "Default (recommended)" entry is not listed again.
      await expect(menu.getByRole("button", { name: /Default \(recommended\)/ })).toHaveCount(0);
      await shot(page, `da-e24-model-menu-${mode}-${zoom}`);
      // Picking a model of another vendor sets vendor and model on the chip.
      await tabs.getByRole("tab", { name: "Codex" }).click();
      await menu.getByRole("button", { name: "gpt-5.2-codex", exact: true }).click();
      await expect(page.locator('[data-part="composer-chip-row"] button').first()).toContainText("gpt-5.2-codex");
      expect(errors).toEqual([]);
    });

    test(`DA-E25 ${mode} ${zoom}%: the permission mode chip after the model chip, with the vendor's own names and the auto warning`, async ({ page }) => {
      const errors = await openDraft(page, mode, zoom);
      await page.locator('[data-part="composer-chip-row"] button').nth(1).click();
      const menu = page.getByRole("menu");
      await expect(menu.getByRole("menuitemradio")).toHaveText(["Ask before edits", "Accept edits", "Plan mode", "auto"]);
      await expect(menu.getByRole("menuitemradio", { name: "auto" })).toHaveAttribute("title", "Auto-approves actions; the vendor decides what still asks.");
      await menu.getByRole("menuitemradio", { name: "auto" }).click();
      const chip = page.locator('[data-part="composer-chip-row"] button').nth(1);
      await expect(chip).toContainText("auto");
      await expect(chip).toHaveAttribute("title", "Auto-approves actions; the vendor decides what still asks.");
      // A pick closes the menu; opening it again shows the new mode checked.
      await expect(page.getByRole("menu")).toHaveCount(0);
      await chip.click();
      await settled(page.getByRole("menu"));
      await shot(page, `da-e25-permission-menu-${mode}-${zoom}`);
      expect(errors).toEqual([]);
    });
  }
}

test("FUG-157: the draft's empty state is centered above the floating composer, not covered by it", async ({ page }) => {
  const errors = await openDraft(page, "light", 100);
  const footerTop = await page.locator('[data-part="slot-footer"]').evaluate((el) => el.getBoundingClientRect().top);
  const bodyTop = await page.locator('[data-part="slot-body"]').evaluate((el) => el.getBoundingClientRect().top);
  const box = await page.getByTestId("draft-empty-state").evaluate(
    (el, edges) => {
      const r = el.getBoundingClientRect();
      return { top: r.top, bottom: r.bottom, ...edges };
    },
    { footerTop, bodyTop },
  );
  expect(box.bottom).toBeLessThanOrEqual(box.footerTop);
  // Centered in the visible part (body top to composer top), within a pixel.
  const visible = (box.bodyTop + box.footerTop) / 2;
  expect(Math.abs((box.top + box.bottom) / 2 - visible)).toBeLessThan(2);
  expect(errors).toEqual([]);
});

test("DA-E21: the first send calls StartSession and the draft becomes the session's slot; an empty prompt sends nothing", async ({ page }) => {
  const errors = await openDraft(page, "light", 100);
  const box = page.getByPlaceholder("Message Fugue, / for commands");
  await box.press("Enter");
  expect(await preview(page)).toBe(0);
  await box.fill("hello there");
  await box.press("Enter");
  await expect.poll(() => preview(page)).toBe(1);
  await expect
    .poll(() => page.evaluate(() => (globalThis as unknown as { __fuguePreview: Preview }).__fuguePreview.opened.map((o) => `${o.in}:${o.pane.sessionId}`)))
    .toEqual(["this:preview-started"]);
  expect(errors).toEqual([]);
});

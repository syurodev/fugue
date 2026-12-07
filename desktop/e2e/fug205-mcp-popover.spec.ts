import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-205: the composer MCP servers popover with 26 servers (1 connecting, 1 needs sign-in, 1 failed, 9 disabled), light and dark.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

async function open(page: Page, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 960 });
  await page.goto(`${server.url}/?session-preview=mcp-popover&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-205 ${mode}: grouped popover, attention jump, filter, sign-in state survives close`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, mode);

    const chip = page.locator('[data-part="mcp-status-chip"]');
    await expect(chip).toContainText("14/26");
    await expect(chip).toHaveAttribute("aria-label", "MCP servers: 14 of 26 connected, 1 connecting, 2 need attention");
    await chip.click();
    const popover = page.locator('[data-part="mcp-status-popover"]');
    await expect(popover).toBeVisible();

    // Section order: Connected, Needs attention, Disabled (collapsed).
    const headings = await popover.locator("h3, [data-mcp-nav][data-nav-key='section:disabled']").allTextContents();
    expect(headings.map((h) => h.replace(/\s+/g, " ").trim())).toEqual(["Connected · 15", "Needs attention · 2", "Disabled · 9"]);
    await expect(popover.getByRole("switch", { name: "Enable brave-search" })).toHaveCount(0);

    // A pending server is Connecting: neutral, no Retry, switch present, and not an attention item.
    const connecting = popover.locator('[data-state="connecting"]');
    await expect(connecting).toHaveCount(1);
    await expect(connecting).toContainText("Connecting…");
    await expect(popover.getByRole("button", { name: "Retry sentry" })).toHaveCount(0);
    await expect(popover.getByRole("switch", { name: "Enable sentry" })).toBeVisible();

    // Full names for typical servers; only one primary action per row; Reconnect is not on every row.
    await expect(popover.getByText("claude.ai Atlassian").first()).toBeVisible();
    await expect(popover.getByRole("button", { name: /^Reconnect/ })).toHaveCount(0);
    await expect(popover.getByRole("button", { name: "Sign in to plugin:atlassian" })).toHaveCount(1);
    await expect(popover.getByRole("button", { name: "Retry idea" })).toHaveCount(1);

    // The row heights stay near 34 px and the popover obeys its size bounds.
    const rowBox = await popover.locator('[data-state="connected"]').first().boundingBox();
    expect(rowBox?.height ?? 0).toBeLessThanOrEqual(36);
    const popBox = await page.locator("[data-part='mcp-status-popover']").locator("xpath=..").boundingBox();
    expect(popBox?.width ?? 0).toBeGreaterThanOrEqual(380);
    expect(popBox?.width ?? 0).toBeLessThanOrEqual(420);
    expect(popBox?.height ?? 0).toBeLessThanOrEqual(480);

    // The summary button scrolls to and focuses the first Needs-attention row.
    const jump = popover.getByRole("button", { name: "2 need attention" });
    await expect(popover.getByText("14 of 26 connected · 1 connecting")).toBeVisible();
    await jump.click();
    const firstAttention = popover.locator("[data-mcp-attention-first]");
    await expect(firstAttention).toBeFocused();
    await expect(firstAttention).toContainText("plugin:atlassian");
    await expect(firstAttention).toBeInViewport();

    // Arrow keys move between rows.
    await page.keyboard.press("ArrowDown");
    await expect(popover.locator('[data-state="failed"]')).toBeFocused();
    await page.keyboard.press("ArrowUp");
    await expect(firstAttention).toBeFocused();

    await page.waitForTimeout(300);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug205-attention-${mode}.png`) });

    // (a) default open popover.
    await page.evaluate(() => {
      (globalThis as unknown as { document: { querySelector(s: string): { scrollTop: number } } }).document.querySelector(
        '[data-part="mcp-server-list"]',
      ).scrollTop = 0;
    });
    await page.waitForTimeout(300);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug205-default-${mode}.png`) });

    // (b) filter in use: a filter that spans all sections, disabled expands while filtering.
    await popover.getByRole("searchbox", { name: "Filter MCP servers" }).fill("p");
    await expect(popover.getByRole("switch", { name: "Enable puppeteer" })).toBeVisible();
    await page.waitForTimeout(300);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug205-filter-${mode}.png`) });
    await popover.getByRole("searchbox", { name: "Filter MCP servers" }).fill("");

    // (c) sign-in step with a pasted callback.
    await popover.getByRole("button", { name: "Sign in to plugin:atlassian" }).click();
    const callback = page.getByPlaceholder("Paste OAuth callback URL");
    await expect(callback).toBeVisible();
    await callback.fill("https://localhost:3118/callback?code=preview-secret&state=abc");
    await page.getByRole("button", { name: "Reveal secret" }).click();
    await expect(callback).toHaveAttribute("type", "text");
    await page.waitForTimeout(300);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug205-signin-${mode}.png`) });

    // Closing the dialog and the popover, then reopening, keeps the flow and the pasted callback.
    await page.keyboard.press("Escape");
    await expect(callback).toBeHidden();
    await chip.click();
    await expect(popover).toBeVisible();
    await popover.getByRole("button", { name: "Continue signing in to plugin:atlassian" }).click();
    await expect(page.getByPlaceholder("Paste OAuth callback URL")).toHaveValue("https://localhost:3118/callback?code=preview-secret&state=abc");

    // Cancel discards the flow.
    await page.getByRole("button", { name: "Cancel", exact: true }).click();
    await chip.click();
    await expect(popover.getByRole("button", { name: "Sign in to plugin:atlassian" })).toBeVisible();
    expect(errors).toEqual([]);
  });
}

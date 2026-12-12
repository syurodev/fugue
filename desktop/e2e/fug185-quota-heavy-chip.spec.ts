import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-185: the static quota-heavy chip for an agy multi-agent command, in the composer before the send and on
// the sent user message, in light and dark. Never for another vendor and never for a lookalike command.

const PROMPT = "Message Fugue, / for commands";
const WHY = "This command runs several model calls in one session and can use a lot of your agy quota.";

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
    if (msg.type() === "error" && !/Failed to load resource/.test(msg.text())) errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

async function open(page: Page, scenario: string, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?session-preview=${scenario}&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await expect(page.getByPlaceholder(PROMPT)).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

const chips = (page: Page) => page.locator('[data-part="quota-heavy-chip"]');
const userMessages = (page: Page) => page.locator('[data-part="user-message"]');

for (const mode of ["light", "dark"] as const) {
  test(`FUG-185 ${mode}: an agy /swarm shows the chip on the sent message and in the composer, a lookalike does not`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, "agy-quota-heavy", mode);

    // The sent messages: only the one that starts /swarm carries the chip.
    await expect(userMessages(page)).toHaveCount(3);
    await expect(chips(page)).toHaveCount(1);
    const swarm = userMessages(page).filter({ hasText: "/swarm split the migration" });
    await expect(swarm.locator('[data-part="quota-heavy-chip"]')).toHaveText("Quota heavy");
    await expect(userMessages(page).filter({ hasText: "/swarmish" }).locator('[data-part="quota-heavy-chip"]')).toHaveCount(0);
    await expect(userMessages(page).filter({ hasText: "/teamwork here" }).locator('[data-part="quota-heavy-chip"]')).toHaveCount(0);

    // The composer: no chip for a half-typed name or a lookalike, a chip once the command is exact.
    const input = page.getByPlaceholder(PROMPT);
    await input.focus();
    await input.pressSequentially("/swarmis");
    await expect(chips(page)).toHaveCount(1);
    await input.fill("/swarmish go");
    await expect(chips(page)).toHaveCount(1);
    await input.fill("  /run-workflow build.js");
    await expect(chips(page)).toHaveCount(2);
    await input.fill("/teamwork plan the release");
    await expect(chips(page)).toHaveCount(2);
    await input.fill("explain /swarm");
    await expect(chips(page)).toHaveCount(1);
    await input.fill("/swarm refactor the cache layer");
    await expect(chips(page)).toHaveCount(2);

    // The tooltip says why, from the keyboard as well as the pointer.
    const composerChip = chips(page).last();
    await composerChip.focus();
    const tip = page.getByText(WHY);
    await expect(tip).toBeVisible();
    // The tooltip fades in; shoot it once it is fully opaque.
    await expect(tip.locator("xpath=..")).toHaveCSS("opacity", "1");
    // The badge takes its colours from the warning tokens, not a fixed hex.
    await expect(composerChip.locator("span").first()).toHaveClass(/bg-tone-warning-bg/);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug185-agy-quota-heavy-${mode}.png`) });

    // Clearing the text clears the chip.
    await input.fill("");
    await expect(chips(page)).toHaveCount(1);
    expect(errors).toEqual([]);
  });

  test(`FUG-185 ${mode}: a Claude session never shows the chip, even for /swarm`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, "claude-quota-heavy", mode);
    await expect(userMessages(page)).toHaveCount(3);
    await expect(chips(page)).toHaveCount(0);
    const input = page.getByPlaceholder(PROMPT);
    await input.focus();
    await input.fill("/swarm refactor the cache layer");
    await expect(input).toHaveValue("/swarm refactor the cache layer");
    await expect(chips(page)).toHaveCount(0);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug185-claude-no-chip-${mode}.png`) });
    expect(errors).toEqual([]);
  });
}

import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-222: the composer's model chip and the team proposal card offer the effort
// levels the vendor's model listing gives the selected model. The Claude listing
// here gives claude-opus-4-7 `high` only and claude-sonnet-4-6 `high, medium`.
// Golden shots in both themes.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

function collectErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

async function shot(page: Page, name: string): Promise<void> {
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

for (const theme of ["light", "dark"] as const) {
  test(`composer model chip offers the selected model's effort levels (${theme})`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const errors = collectErrors(page);
    await page.goto(`${server.url}/?session-preview=draft-model-effort&theme=${theme}`, { waitUntil: "networkidle" });
    const chip = page.locator('[data-part="composer-chip-row"] button').first();
    await expect(chip).toContainText("claude-sonnet-4-6");

    await chip.click();
    const menu = page.locator('[data-part="model-menu"]');
    await expect(menu).toBeVisible();
    await menu.locator('[data-part="effort-submenu-trigger"]').click();
    const effort = page.locator('[data-part="effort-submenu"]');
    await expect(effort).toBeVisible();
    // The selected model (sonnet) offers high and medium, so those and Auto are the buttons.
    await expect(effort.getByRole("button")).toHaveText(["Auto", "med", "high"]);
    await effort.getByRole("button", { name: "med" }).click();
    await expect(effort.getByRole("button", { name: "med" })).toHaveAttribute("aria-pressed", "true");
    await expect(effort).toHaveCSS("opacity", "1");
    await shot(page, `fug222-composer-effort-levels-${theme}`);

    // Opus offers `high` only: picking it resets the medium effort to Auto and says so.
    await menu.getByRole("button", { name: "claude-opus-4-7", exact: true }).click();
    await expect(page.getByText("medium is not available for claude-opus-4-7")).toBeVisible();
    await expect(chip).toContainText("claude-opus-4-7");
    await expect(chip).not.toContainText("medium");
    await expect(menu).toHaveCount(0);
    await shot(page, `fug222-composer-effort-reset-${theme}`);

    // Reopened, the submenu offers Auto and high only, with Auto selected.
    await chip.click();
    await menu.locator('[data-part="effort-submenu-trigger"]').click();
    await expect(effort.getByRole("button")).toHaveText(["Auto", "high"]);
    await expect(effort.getByRole("button", { name: "Auto" })).toHaveAttribute("aria-pressed", "true");

    expect(errors).toEqual([]);
    await context.close();
  });

  test(`team proposal card offers each role's per-model effort levels (${theme})`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 960 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const errors = collectErrors(page);
    await page.goto(`${server.url}/?team-preview=1&scene=proposal-model-effort&theme=${theme}`, { waitUntil: "networkidle" });
    await expect(page.locator('[data-part="proposal-tree"]')).toBeVisible();

    const node = (task: string) => page.locator(`[data-part="proposal-node"][data-task="${task}"]`);
    const effortTrigger = (task: string) => node(task).locator('[data-part="proposal-node-effort"] button[role="combobox"]');

    // Backend runs the model that offers `high` only; frontend the one that offers `high, medium`.
    await effortTrigger("backend").focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("option")).toHaveText(["Auto", "high"]);
    await page.keyboard.press("Escape");
    await effortTrigger("frontend").focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("option")).toHaveText(["Auto", "med", "high"]);
    await expect(page.getByRole("listbox")).toHaveCSS("opacity", "1");
    await settle(page);
    await shot(page, `fug222-proposal-effort-levels-${theme}`);
    await page.keyboard.press("Escape");

    // Switching frontend from the model with `medium` to the one without resets the effort and shows the hint.
    const modelTrigger = node("frontend").locator('button[role="combobox"]').first();
    await modelTrigger.focus();
    await page.keyboard.press("Enter");
    await page.getByRole("option", { name: "claude-opus-4-7" }).click();
    await expect(node("frontend").locator('[data-part="proposal-node-effort-note"]')).toContainText("medium is not available for claude-opus-4-7");
    await expect(node("frontend").locator('[data-part="proposal-node-profile"]')).toHaveText("claude / claude-opus-4-7");
    await settle(page);
    await shot(page, `fug222-proposal-effort-reset-${theme}`);

    expect(errors).toEqual([]);
    await context.close();
  });
}

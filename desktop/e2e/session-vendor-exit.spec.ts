import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-168: the card of a vendor process that exited by itself, locked and unlocked, with golden shots in light and dark.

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
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

async function open(page: Page, scenario: string, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?session-preview=${scenario}&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

const shot = async (page: Page, name: string) => {
  // The section opens with a height transition and the list measures it as it changes: shoot once it settles.
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
};

for (const mode of ["light", "dark"] as const) {
  test(`FUG-168 ${mode}: the vendor exit card names the vendor and code, keeps the stderr tail closed and plain, and the closed banner offers New session`, async ({
    page,
  }) => {
    const errors = watchErrors(page);
    await open(page, "vendor-exit", mode);
    const card = page.locator('[data-part="vendor-exit"]');
    await expect(card).toContainText("Claude exited (code 1)");
    await expect(card).toHaveAttribute("data-locked", "false");
    await expect(page.getByTestId("stopped-session-banner")).toBeVisible();
    await expect(page.getByTestId("stopped-new-session-btn")).toBeVisible();

    // The tail starts closed.
    const trigger = card.getByRole("button", { name: "Last stderr output" });
    await expect(trigger).toHaveAttribute("aria-expanded", "false");
    await expect(card).not.toContainText("resolveDeferredTool");
    await shot(page, `fug168-vendor-exit-closed-${mode}`);

    // Opened, it is plain text: no link, no markup, no markdown.
    await trigger.click();
    await expect(card).toContainText("resolveDeferredTool");
    await expect(card).toContainText("**not bold either**");
    await expect(card).toContainText("<b>not bold</b>");
    await expect(card.locator('a, b, strong, [data-part="markdown"]')).toHaveCount(0);
    await shot(page, `fug168-vendor-exit-open-${mode}`);
    expect(errors).toEqual([]);
  });

  test(`FUG-168 ${mode}: a locked vendor exit card says to unlock the vault`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, "vendor-exit-locked", mode);
    const card = page.locator('[data-part="vendor-exit"]');
    await expect(card).toHaveAttribute("data-locked", "true");
    await expect(card).toContainText("Claude exited");
    await expect(card).not.toContainText("(code");
    await expect(card).toContainText("Unlock the vault to see the details.");
    await expect(card.getByRole("button")).toHaveCount(0);
    await expect(page.getByTestId("stopped-new-session-btn")).toBeVisible();
    await shot(page, `fug168-vendor-exit-locked-${mode}`);
    expect(errors).toEqual([]);
  });
}

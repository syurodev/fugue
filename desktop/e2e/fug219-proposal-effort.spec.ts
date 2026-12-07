import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-219: the team proposal card shows an effort selector beside "Role model"
// for a role whose vendor offers effort levels, and none for a role whose
// vendor has none. Golden shots in both themes.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

for (const theme of ["light", "dark"] as const) {
  test(`team proposal with a role effort selector (${theme})`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 960 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });

    await page.goto(`${server.url}/?team-preview=1&scene=proposal-effort&theme=${theme}`, { waitUntil: "networkidle" });
    await page.evaluate(async () => {
      await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
    });
    await expect(page.locator('[data-part="proposal-tree"]')).toBeVisible();

    const node = (task: string) => page.locator(`[data-part="proposal-node"][data-task="${task}"]`);
    await expect(node("backend").locator('[data-part="proposal-node-effort"]')).toBeVisible();
    await expect(node("frontend").locator('[data-part="proposal-node-effort"]')).toBeVisible();
    await expect(node("backend").locator('[data-part="proposal-node-profile"]')).toHaveText("claude / claude-sonnet · high");
    await expect(node("frontend").locator('[data-part="proposal-node-profile"]')).toHaveText("claude / claude-sonnet · medium");
    // The reviewer's vendor has no effort levels: no selector, and no effort on its line.
    await expect(node("reviewer").locator('[data-part="proposal-node-effort"]')).toHaveCount(0);
    await expect(node("reviewer").locator('[data-part="proposal-node-profile"]')).toHaveText("agy / gemini-3-pro");

    const file = path.join(SHOTS_DIR, `fug219-proposal-effort-${theme}.png`);
    await page.screenshot({ path: file });
    expect(fs.statSync(file).size).toBeGreaterThan(10_000);

    // Changing the effort marks the card edited and updates the role line.
    const trigger = node("backend").locator('[data-part="proposal-node-effort"] button[role="combobox"]');
    await trigger.focus();
    await page.keyboard.press("Enter");
    await page.getByRole("option", { name: "low", exact: true }).click();
    await expect(node("backend").locator('[data-part="proposal-node-profile"]')).toHaveText("claude / claude-sonnet · low");
    await expect(page.getByRole("button", { name: "Approve with edits" })).toBeVisible();

    expect(errors).toEqual([]);
    await context.close();
  });
}

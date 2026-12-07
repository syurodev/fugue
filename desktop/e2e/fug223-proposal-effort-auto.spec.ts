import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-223: Auto is always offered, and choosing it on a role that had an effort
// sends the clear, so the card can be approved with edits and the role line
// shows no effort. Golden shots in both themes.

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
  test(`team proposal with Auto chosen on a role that had an effort (${theme})`, async ({ browser }) => {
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
    await expect(node("backend").locator('[data-part="proposal-node-profile"]')).toHaveText("claude / claude-sonnet · high");

    const trigger = node("backend").locator('[data-part="proposal-node-effort"] button[role="combobox"]');
    await trigger.focus();
    await page.keyboard.press("Enter");
    await page.getByRole("option", { name: "Auto", exact: true }).click();
    await expect(node("backend").locator('[data-part="proposal-node-profile"]')).toHaveText("claude / claude-sonnet");
    await expect(page.getByRole("button", { name: "Approve with edits" })).toBeVisible();
    await expect(node("backend").locator('[data-part="proposal-node-effort"] button[role="combobox"]')).toHaveText("Auto");
    await expect(page.getByText("Choose an effort")).toHaveCount(0);

    const file = path.join(SHOTS_DIR, `fug223-proposal-effort-auto-${theme}.png`);
    await page.screenshot({ path: file });
    expect(fs.statSync(file).size).toBeGreaterThan(10_000);

    expect(errors).toEqual([]);
    await context.close();
  });
}

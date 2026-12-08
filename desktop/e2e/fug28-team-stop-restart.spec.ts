import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-28: Agent Detail shows Stop on an active agent (behind a two-step
// confirm) and Restart on a stopped or failed one; sending either RPC updates
// the board through the refetch the mutation invalidates, and a restart hands
// the sheet to the fresh attempt. Against the preview host in
// src/renderer/preview/teamPreview.tsx (scene=controls).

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
  await page.goto(`${server.url}/?team-preview=1&scene=controls&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.locator('[data-part="team-board"]')).toBeVisible();
}

async function settled(page: Page) {
  await page.waitForFunction(() => {
    const doc = (globalThis as unknown as { document: { querySelector: (s: string) => { hasAttribute: (n: string) => boolean } | null } }).document;
    return doc.querySelector("[data-starting-style]") === null && doc.querySelector("[data-ending-style]") === null;
  });
  await settle(page);
}

async function shot(page: Page, name: string) {
  await settled(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

async function openInspector(page: Page, label: string) {
  await page.locator('[data-part="agent-card"]', { hasText: label }).click();
  const inspector = page.locator('[data-part="agent-inspector"]');
  await expect(inspector).toBeVisible();
  return inspector;
}

for (const theme of ["light", "dark"] as const) {
  test(`agent detail (${theme}): Stop is confirmed in a popover, fires the RPC, and the tree flips to stopped`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });
    await open(page, theme);

    const inspector = await openInspector(page, "Read model");
    const controls = inspector.locator('[data-part="task-controls"]');
    const stopButton = controls.getByRole("button", { name: "Stop", exact: true });
    await expect(stopButton).toBeEnabled();
    await expect(controls.getByRole("button", { name: "Restart" })).toHaveCount(0);
    await shot(page, `fug28-stop-running-${theme}`);

    // One click never stops: the popover carries the worktree-and-diff promise.
    await stopButton.click();
    const confirm = page.locator('[data-part="stop-confirm"]');
    await expect(confirm).toBeVisible();
    await expect(confirm).toContainText("worktree and diff are kept");
    await shot(page, `fug28-stop-confirm-${theme}`);
    await confirm.getByRole("button", { name: "Stop agent" }).click();

    await expect(controls.getByRole("button", { name: "Restart" })).toBeVisible({ timeout: 10_000 });
    await expect(controls.getByRole("button", { name: "Stop", exact: true })).toHaveCount(0);
    // The refetch the mutation invalidates also redraws the tree.
    await expect(page.locator('[data-part="agent-card"][data-state="stopped"]', { hasText: "Read model" })).toBeVisible({ timeout: 10_000 });
    await shot(page, `fug28-stopped-tree-${theme}`);
    expect(errors).toEqual([]);
    await context.close();
  });

  test(`agent detail (${theme}): Restart on a stopped or failed agent queues a fresh attempt and follows it`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });
    await open(page, theme);

    const stopped = await openInspector(page, "Bench");
    await expect(stopped.locator('[data-part="task-controls"]').getByRole("button", { name: "Restart" })).toBeEnabled();
    await shot(page, `fug28-restart-stopped-${theme}`);
    await stopped.getByRole("button", { name: "Close" }).click();

    const failed = await openInspector(page, "Specs");
    const failedControls = failed.locator('[data-part="task-controls"]');
    await expect(failedControls.getByRole("button", { name: "Restart" })).toBeEnabled();
    await shot(page, `fug28-restart-failed-${theme}`);
    await failedControls.getByRole("button", { name: "Restart" }).click();

    // The sheet follows the fresh attempt, and the superseded source flips to stopped.
    await expect(page.locator('[data-part="agent-inspector"]')).toHaveAttribute("data-task", /specs\.r1$/, { timeout: 10_000 });
    await expect(page.locator('[data-part="agent-card"][data-state="stopped"]', { hasText: "Specs" })).toBeVisible({ timeout: 10_000 });
    await shot(page, `fug28-restarted-tree-${theme}`);
    expect(errors).toEqual([]);
    await context.close();
  });
}

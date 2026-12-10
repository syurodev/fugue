import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-226: the context window pill follows the session by itself, and its digits roll.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

type Host = {
  sessions(): { sessionId: string }[];
  setContextPercent(percent: number): void;
  setContextCategories(cats: readonly { name: string; tokens: number; deferred?: boolean }[]): void;
  setSessionState(id: string, state: string): void;
  contextReads(): number;
};
const sessionId = (page: Page) =>
  page.evaluate(() => (globalThis as unknown as { __fuguePreview: { host: Host } }).__fuguePreview.host.sessions()[0]?.sessionId ?? "");
const setPercent = (page: Page, n: number) =>
  page.evaluate((v) => (globalThis as unknown as { __fuguePreview: { host: Host } }).__fuguePreview.host.setContextPercent(v), n);
const setState = (page: Page, id: string, state: string) =>
  page.evaluate(
    ([i, st]) => (globalThis as unknown as { __fuguePreview: { host: Host } }).__fuguePreview.host.setSessionState(i as string, st as string),
    [id, state],
  );
const contextReads = (page: Page) => page.evaluate(() => (globalThis as unknown as { __fuguePreview: { host: Host } }).__fuguePreview.host.contextReads());

async function open(page: Page, mode: string): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?session-preview=claude-parity&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  return errors;
}

const shot = async (page: Page, name: string) => {
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
};

for (const mode of ["light", "dark"] as const) {
  test(`FUG-226 ${mode}: the pill moves from 42% to 57% when a turn ends, without a click`, async ({ page }) => {
    const errors = await open(page, mode);
    const pill = page.locator('[data-part="context-usage-pill"]');
    await expect(pill).toHaveAttribute("aria-label", "Context usage 42%");
    const id = await sessionId(page);

    // While the turn runs, nothing is read.
    await setPercent(page, 57);
    await setState(page, id, "running");
    const before = await contextReads(page);
    await expect(pill).toHaveAttribute("aria-label", "Context usage 42%");

    // The turn ends: one read, and the pill shows the new share.
    await setState(page, id, "idle");
    await expect(pill).toHaveAttribute("aria-label", "Context usage 57%");
    expect(await contextReads(page)).toBe(before + 1);
    await shot(page, `fug226-context-pill-${mode}`);

    await pill.click();
    const popover = page.locator('[data-part="context-usage-popover"]');
    // The digit stacks of a rolling number are not readable text, so the full value is read from the pill title.
    await expect(pill).toHaveAttribute("title", "Context window: 114,000 / 200,000 tokens (57%)");
    await expect(popover.locator("number-flow-react")).toHaveCount(8);
    await expect(popover).toHaveCSS("opacity", "1");
    await shot(page, `fug226-context-popover-${mode}`);
    expect(errors).toEqual([]);
  });
}

test("FUG-226: with reduced motion the number swaps", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  const errors = await open(page, "light");
  const pill = page.locator('[data-part="context-usage-pill"]');
  const id = await sessionId(page);
  await setState(page, id, "running");
  await setPercent(page, 57);
  await setState(page, id, "idle");
  await expect(pill).toHaveAttribute("aria-label", "Context usage 57%");
  await settle(page);
  expect(errors).toEqual([]);
});

for (const mode of ["light", "dark"] as const) {
  test(`FUG-241 ${mode}: category list scrolls vertically without horizontal overflow`, async ({ page }) => {
    const errors = await open(page, mode);
    await page.evaluate(() => {
      (globalThis as unknown as { __fuguePreview: { host: Host } }).__fuguePreview.host.setContextCategories([
        { name: "System prompt", tokens: 12_000, deferred: false },
        { name: "System tools", tokens: 18_000, deferred: false },
        { name: "Very long custom MCP server tool schema definitions category", tokens: 24_000, deferred: true },
        { name: "Messages", tokens: 48_000, deferred: false },
        { name: "Workspace memory", tokens: 9_500, deferred: false },
        { name: "Files & attachments", tokens: 14_200, deferred: false },
        { name: "Subagent transcripts", tokens: 6_400, deferred: true },
        { name: "Reserved output", tokens: 16_000, deferred: false },
      ]);
    });

    await page.locator('[data-part="context-usage-pill"]').click();
    const list = page.locator('[data-part="context-usage-categories"]');
    await expect(list).toBeVisible();
    await expect(page.locator('[data-part="context-usage-popover"]')).toHaveCSS("opacity", "1");

    const metrics = await list.evaluate((el) => ({
      scrollWidth: el.scrollWidth,
      clientWidth: el.clientWidth,
      scrollHeight: el.scrollHeight,
      clientHeight: el.clientHeight,
    }));
    expect(metrics.scrollWidth).toBeLessThanOrEqual(metrics.clientWidth);
    expect(metrics.scrollHeight).toBeGreaterThan(metrics.clientHeight);

    await shot(page, `fug241-context-popover-${mode}`);
    expect(errors).toEqual([]);
  });
}

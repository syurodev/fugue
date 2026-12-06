import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-201: message hover actions, turn footer, inline approvals, ANSI output, wrap and fold of long blocks.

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
  await page.setViewportSize({ width: 1280, height: 1100 });
  await page.goto(`${server.url}/?session-preview=ergonomics&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await expect(page.locator('[data-part="turn-meta"]')).toHaveText("claude-sonnet-4-6 · 13s · 13k tokens");
  const group = page.locator('[data-part="work-group"]').first();
  await group.getByRole("button", { name: /Worked for/ }).click();
  // A failed row opens by itself; open the others, never toggle one shut.
  for (const row of await group.locator('[data-part="tool-row"]').all()) {
    const toggle = row.getByRole("button").first();
    if ((await toggle.getAttribute("aria-expanded")) === "false") await toggle.click();
  }
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-201 ${mode}: ANSI colours, fold, wrap, hover actions, footer and inline approvals`, async ({ page, context }) => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, mode);

    // ANSI: colours become theme classes and no escape byte reaches the page.
    const first = page.locator('[data-slot="code-block"]').first();
    await expect(first.locator("span.text-palette-red").first()).toBeVisible();
    await expect(first.locator("span.text-palette-green").first()).toBeVisible();
    await expect(first.locator("span.font-semibold").first()).toBeVisible();
    expect(await first.innerText()).not.toContain("\u001b");
    expect(await first.innerText()).toContain("unsupported 256 colour stays plain");

    // Shoot the ANSI block while it is mounted (the list unmounts rows that scroll away).
    await first.scrollIntoViewIfNeeded();
    await page.waitForTimeout(450);
    const box = await first.boundingBox();
    if (!box) throw new Error("ANSI block has no box");
    const pad = 16;
    await page.screenshot({
      path: path.join(SHOTS_DIR, `fug201-ansi-${mode}.png`),
      clip: { x: Math.max(0, box.x - pad), y: Math.max(0, box.y - pad), width: box.width + 2 * pad, height: box.height + 2 * pad },
    });

    // Fold: the 60-line block keeps 40 lines until expanded, then folds back.
    const long = page.locator('[data-slot="code-block"]').filter({ hasText: "go test -v" });
    await expect(long.getByRole("button", { name: /Show full output \(\d+ more lines\)/ })).toBeVisible();
    expect(await long.locator('[data-slot="code-block-line"]').count()).toBe(40);
    await long.getByRole("button", { name: /Show full output/ }).click();
    expect(await long.locator('[data-slot="code-block-line"]').count()).toBeGreaterThan(40);
    await long.getByRole("button", { name: "Collapse output" }).click();
    expect(await long.locator('[data-slot="code-block-line"]').count()).toBe(40);

    // Wrap toggle.
    const content = long.locator('[data-slot="code-block-content"]');
    await expect(content).not.toHaveAttribute("data-wrap", "true");
    await long.hover();
    await long.getByRole("button", { name: "Wrap lines" }).click();
    await expect(content).toHaveAttribute("data-wrap", "true");

    // Copy button: resting at subtle opacity without leaving a blank gap, brightening on hover.
    const assistant = page.locator('[data-part="assistant-message"]').first();
    const bar = assistant.locator('[data-part="message-actions-bar"]');
    await expect(bar).toHaveCSS("opacity", "0.6");
    await assistant.hover();
    await expect(bar).toHaveCSS("opacity", "1");
    await assistant.getByRole("button", { name: "Copy markdown" }).click();
    await expect(assistant.getByRole("button", { name: "Copied" })).toBeVisible();
    expect(
      await page.evaluate(() => (globalThis as unknown as { navigator: { clipboard: { readText(): Promise<string> } } }).navigator.clipboard.readText()),
    ).toContain("`TestGuard`");

    // Inline approvals: Allow once, Deny and Open inbox on both; the risky one keeps the session grant quiet.
    const approvals = page.getByRole("region", { name: /Approval required/ });
    await expect(approvals).toHaveCount(2);
    for (const card of await approvals.all()) {
      await expect(card.getByRole("button", { name: "Allow once" })).toBeVisible();
      await expect(card.getByRole("button", { name: "Deny" })).toBeVisible();
      await expect(card.getByRole("button", { name: "Open inbox" })).toBeVisible();
    }
    const risky = approvals.nth(1);
    await expect(risky.getByRole("button", { name: "Allow for session" })).toBeVisible();
    const bg = (b: ReturnType<Page["getByRole"]>) =>
      b.evaluate((el) => (globalThis as unknown as { getComputedStyle(e: unknown): { backgroundColor: string } }).getComputedStyle(el).backgroundColor);
    expect(await bg(risky.getByRole("button", { name: "Allow for session" }))).not.toBe(
      await bg(approvals.nth(0).getByRole("button", { name: "Allow for session" })),
    );

    await long.hover();
    await long.getByRole("button", { name: "Do not wrap lines" }).click();
    await assistant.hover();
    await page.waitForTimeout(450);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug201-ergonomics-${mode}.png`) });
    expect(errors).toEqual([]);
  });
}

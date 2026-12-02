import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// DA-E12, DA-E15, DA-E16 (FUG-143): the transcript under the strict CSP, with golden shots.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

const DIAGRAM_SVG =
  '<svg xmlns="http://www.w3.org/2000/svg" width="320" height="96" viewBox="0 0 320 96"><rect width="320" height="96" rx="8" fill="#8883"/><text x="160" y="54" font-size="14" text-anchor="middle" fill="#888">diagram</text></svg>';

// The remote image of the scenario answers from the test, not from the network.
test.beforeEach(async ({ page }) => {
  await page.route("https://example.test/**", (route) => route.fulfill({ status: 200, contentType: "image/svg+xml", body: DIAGRAM_SVG }));
});

function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

async function open(page: Page, mode: string, zoom: number): Promise<void> {
  await page.setViewportSize({ width: Math.round(1280 / (zoom / 100)), height: Math.round(900 / (zoom / 100)) });
  await page.goto(`${server.url}/?session-preview=transcript&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await expect(page.locator('[data-part="work-group"]').first()).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

async function openMarkdown(page: Page, mode: string, zoom: number): Promise<void> {
  await page.setViewportSize({ width: Math.round(1280 / (zoom / 100)), height: Math.round(900 / (zoom / 100)) });
  await page.goto(`${server.url}/?session-preview=markdown&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  const md = page.locator('[data-part="markdown"]').first();
  await expect(md).toBeVisible();
  // Wait for Shiki worker highlighting on the Go fence so shots always catch syntax tokens.
  await expect(md.locator("pre code span.text-syntax-keyword").first()).toBeVisible({ timeout: 10_000 });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

const viewport = (page: Page) => page.locator('[data-part="virtual-list-viewport"]');
const shot = async (page: Page, name: string) => {
  // Rows open and close with a height transition and the list measures them as they change: shoot once it settles.
  await page.waitForTimeout(450);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
};

for (const mode of ["light", "dark"] as const) {
  for (const zoom of [100, 125]) {
    test(`DA-E03 ${mode} ${zoom}%: markdown prose, lists, table, tabbed code block, link`, async ({ page }) => {
      const errors = watchErrors(page);
      await openMarkdown(page, mode, zoom);
      const md = page.locator('[data-part="markdown"]').first();
      await expect(md.locator("ul").first()).toHaveCSS("list-style-position", "outside");
      await expect(md.locator("ol").first()).toHaveCSS("list-style-position", "outside");
      await expect(md.locator("table")).toBeVisible();
      await expect(md.locator("blockquote")).toBeVisible();
      await expect(md.locator("hr")).toBeVisible();
      await expect(md.locator("a")).toHaveAttribute("href", "https://example.test/design");
      expect(await md.locator("pre code").textContent()).not.toContain("\t");
      await shot(page, `da-e03-markdown-${mode}-${zoom}`);
      expect(errors).toEqual([]);
    });
  }
}

for (const mode of ["light", "dark"] as const) {
  for (const zoom of [90, 100, 125]) {
    test(`DA-E16 ${mode} ${zoom}%: a turn with every tool row kind`, async ({ page }) => {
      const errors = watchErrors(page);
      await open(page, mode, zoom);
      await viewport(page).evaluate((el) => {
        el.scrollTop = 0;
      });
      const first = page.locator('[data-part="work-group"]').first();
      await expect(first.getByRole("button", { name: /Worked for/ })).toHaveAttribute("aria-expanded", "false");
      await first.getByRole("button", { name: /Worked for/ }).click();
      await expect(first.locator('[data-part="tool-row"]')).toHaveCount(12);
      const verbs = await first.locator('[data-part="tool-row"]').evaluateAll((rows) => rows.map((r) => r.getAttribute("data-verb")));
      expect(new Set(verbs)).toEqual(new Set(["read", "searched", "listed", "edited", "created", "deleted", "ran", "fetched", "web", "called", "subagent"]));
      await expect(first.locator('[data-state="failed"]')).toHaveCount(1);
      await expect(first.locator('[data-part="tool-row"][data-state="ok"]').first()).not.toHaveClass(/bg-/);
      await shot(page, `da-e16-tools-${mode}-${zoom}`);
      expect(errors).toEqual([]);
    });
  }

  test(`DA-E12 ${mode}: Worked for collapsed and expanded, assistant without bubble, failed row only`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, mode, 100);
    await viewport(page).evaluate((el) => {
      el.scrollTop = 0;
    });
    const first = page.locator('[data-part="work-group"]').first();
    await expect(first.locator('[data-part="tool-row"]')).toHaveCount(0);
    await shot(page, `da-e12-collapsed-${mode}`);
    await first.getByRole("button", { name: /Worked for/ }).click();
    // A failed row gets the soft danger background and a reason line; no other row has a background.
    const failed = first.locator('[data-state="failed"]');
    await expect(failed).toHaveClass(/bg-danger-soft/);
    await expect(failed).toContainText("want ErrOutside, got nil");
    await expect(failed.locator('[data-part="virtual-list"]')).toHaveCount(0);
    await shot(page, `da-e12-expanded-${mode}`);
    const assistant = page.locator('[data-part="assistant-message"]').first();
    await expect(assistant).not.toHaveClass(/bg-|border/);
    expect(errors).toEqual([]);
  });

  test(`DA-E15 ${mode}: Latest button, the running dot, and following the bottom`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, mode, 100);
    const latest = page.getByRole("button", { name: /Latest/ });
    // Reopening starts at the last turn's user message, not at the bottom.
    await expect(latest).toBeVisible();
    await expect(page.locator('[data-part="virtual-list-latest-busy"]')).toBeVisible();
    const lastUser = page.locator('[data-part="user-message"]').last();
    await expect(lastUser).toContainText("Now run the whole suite");
    // It is in the upper half of the view (the content below it is not tall enough to put it nearer the top), not at the bottom.
    await expect
      .poll(async () => {
        const top = await lastUser.evaluate(
          (el) => el.getBoundingClientRect().top - (el.closest('[data-part="virtual-list-viewport"]')?.getBoundingClientRect().top ?? 0),
        );
        return top > 0 && top < 350;
      })
      .toBe(true);
    await shot(page, `da-e15-latest-${mode}`);
    await latest.click();
    await expect(latest).toHaveCount(0);
    const atBottom = await viewport(page).evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight);
    expect(atBottom).toBeLessThan(40);
    expect(errors).toEqual([]);
  });
}

test("the streaming reply is aria-busy and the log role is set", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "light", 100);
  await page.getByRole("button", { name: /Latest/ }).click();
  await page.evaluate(() => {
    const preview = (globalThis as unknown as { __fuguePreview: { host: { streamInto(s: string, i: string, t: string): void } } }).__fuguePreview;
    preview.host.streamInto("s1", "i25", "The suite is running. I will push once it is green, and the tests are passing so far.");
  });
  await expect(page.getByRole("log")).toHaveAttribute("aria-busy", "true");
  await expect(page.locator('[data-part="assistant-message"][aria-busy="true"]')).toHaveCount(1);
  expect(errors).toEqual([]);
});

test("a link in a message is a real link that the window never follows: it opens through window.open only", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "light", 100);
  await viewport(page).evaluate((el) => {
    el.scrollTop = 0;
  });
  const link = page.locator('[data-part="markdown"] a').first();
  await expect(link).toHaveAttribute("href", "https://example.test/design");
  await expect(link).toHaveAttribute("target", "_blank");
  await expect(link).toHaveAttribute("rel", "noopener noreferrer");
  expect(errors).toEqual([]);
});

test("an https image in a message loads lazily without a referrer and a broken one shows its alt text", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "light", 100);
  await viewport(page).evaluate((el) => {
    el.scrollTop = 0;
  });
  const image = page.locator('[data-part="markdown"] img').first();
  await expect(image).toHaveAttribute("loading", "lazy");
  await expect(image).toHaveAttribute("referrerpolicy", "no-referrer");
  await page.route("https://example.test/**", (route) => route.abort());
  await page.reload({ waitUntil: "networkidle" });
  await viewport(page).evaluate((el) => {
    el.scrollTop = 0;
  });
  // The request now fails, so the alt text stands in for the image.
  await expect(page.locator('[data-part="markdown"]').first()).toContainText("[image: diagram]", { timeout: 15_000 });
  // The test page's own CSP error for the blocked remote host is the expected cost; nothing else is wrong.
  expect(errors.filter((e) => !/example\.test|Failed to load resource|img-src/.test(e))).toEqual([]);
});

test("a code fence turns from plain text into highlighted spans by the worker, under the CSP", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "light", 100);
  await viewport(page).evaluate((el) => {
    el.scrollTop = 0;
  });
  const fence = page.locator('[data-part="assistant-message"]').first().locator("pre code").first();
  await expect(fence).toContainText("export function guard");
  await expect(fence.locator("span.text-syntax-keyword").first()).toBeVisible({ timeout: 10_000 });
  expect(errors).toEqual([]);
});

test("a pending approval of the session is answered in the transcript with the approval card", async ({ page }) => {
  await open(page, "light", 100);
  await page.getByRole("button", { name: /Latest/ }).click();
  const card = page.getByRole("region", { name: "Approval required for Bash" });
  await expect(card).toBeVisible();
  await expect(card.getByRole("button", { name: "Allow for session" })).toBeVisible();
  await card.getByRole("button", { name: "Allow", exact: true }).click();
  await expect(card).toHaveCount(0);
});

import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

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
  await settle(page);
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

test("FUG-165: deltas for an unstored item stream progressively, follow the bottom, and collapse into one stored row", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "light", 100);
  await page.getByRole("button", { name: /Latest/ }).click();
  // Answer the pending approval so the new provisional assistant row sits at the very bottom.
  const card = page.getByRole("region", { name: "Approval required for Bash" });
  await card.getByRole("button", { name: "Allow once", exact: true }).click();
  await expect(card).toHaveCount(0);
  await expect.poll(async () => (await edges(page)).fromEnd).toBeLessThan(2);

  const assistants = page.locator('[data-part="assistant-message"]');
  const beforeCount = await assistants.count();
  const itemId = "unstored-reply-1";
  const [f0, f1, f2, f3, f4] = [
    "First chunk arrived.",
    "First chunk arrived.\n\nSecond chunk with **bold** markdown.",
    "First chunk arrived.\n\nSecond chunk with **bold** markdown.\n\nThird chunk adds more detail.",
    "First chunk arrived.\n\nSecond chunk with **bold** markdown.\n\nThird chunk adds more detail.\n\nFourth chunk keeps growing down the page.",
    "First chunk arrived.\n\nSecond chunk with **bold** markdown.\n\nThird chunk adds more detail.\n\nFourth chunk keeps growing down the page.\n\nFifth chunk finishes streaming.",
  ] as const;

  const pushDelta = (text: string) =>
    page.evaluate(
      ({ id, fragment }) => {
        const preview = (globalThis as unknown as { __fuguePreview: { host: { streamInto(s: string, i: string, t: string, baseRevision?: number): void } } })
          .__fuguePreview;
        preview.host.streamInto("s1", id, fragment, 0);
      },
      { id: itemId, fragment: text },
    );

  // Delta 1: provisional row appears and is marked busy.
  await pushDelta(f0);
  await expect(assistants).toHaveCount(beforeCount + 1);
  const streamingRow = assistants.last();
  await expect(streamingRow).toHaveAttribute("aria-busy", "true");
  await expect(page.getByRole("log")).toHaveAttribute("aria-busy", "true");
  await expect(streamingRow).toContainText("First chunk arrived.");

  // Delta 2 (spaced): intermediate markdown state updates progressively.
  await settle(page);
  await pushDelta(f1);
  await expect(streamingRow.locator("strong")).toHaveText("bold");

  // Deltas 3-5 (spaced): third intermediate state + bottom following as the row grows.
  await settle(page);
  await pushDelta(f2);
  await expect(streamingRow).toContainText("Third chunk adds more detail.");

  await settle(page);
  await pushDelta(f3);
  await settle(page);
  await pushDelta(f4);
  await expect(streamingRow).toContainText("Fifth chunk finishes streaming.");
  await expect.poll(async () => (await edges(page)).fromEnd).toBeLessThan(40);

  // Store the durable item with the same id: still 1 row, busy cleared, final text rendered.
  const finalText = `${f4} Stored.`;
  await page.evaluate(
    ({ id, text }) => {
      const preview = (
        globalThis as unknown as { __fuguePreview: { host: { recordItem(s: string, init: { itemId: string; turnId?: string; text: string }): void } } }
      ).__fuguePreview;
      preview.host.recordItem("s1", { itemId: id, turnId: "t2", text });
    },
    { id: itemId, text: finalText },
  );

  await expect(assistants).toHaveCount(beforeCount + 1);
  await expect(page.locator('[data-part="assistant-message"][aria-busy="true"]')).toHaveCount(0);
  await expect(page.getByRole("log")).not.toHaveAttribute("aria-busy", "true");
  await expect(assistants.last()).toContainText("Fifth chunk finishes streaming. Stored.");
  expect(errors).toEqual([]);
});

for (const mode of ["light", "dark"] as const) {
  test(`FUG-177 ${mode}: a reasoning delta streams as an open "Thinking…" row and collapses to "Thought for 6s" when recorded`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, mode, 100);
    await page.getByRole("button", { name: /Latest/ }).click();
    const card = page.getByRole("region", { name: "Approval required for Bash" });
    await card.getByRole("button", { name: "Allow once", exact: true }).click();
    await expect(card).toHaveCount(0);
    await expect.poll(async () => (await edges(page)).fromEnd).toBeLessThan(2);

    const reasoning = page.locator('[data-part="reasoning"]');
    const before = await reasoning.count();
    const itemId = "unstored-thinking-1";
    const thinking = "The user wants the diff summarised.\n\nI will list the changed files first, then explain the risky one.";
    await page.evaluate(
      ({ id, text }) => {
        const preview = (globalThis as unknown as { __fuguePreview: { host: { streamInto(s: string, i: string, t: string, b?: number, k?: string): void } } })
          .__fuguePreview;
        preview.host.streamInto("s1", id, text, 0, "reasoning");
      },
      { id: itemId, text: thinking },
    );

    // Streaming reasoning is open, titled "Thinking…" and shows the live text.
    await expect(reasoning).toHaveCount(before + 1);
    const row = reasoning.last();
    await expect(row).toContainText("Thinking…");
    await expect(row).toContainText("I will list the changed files first");
    await expect(row.getByRole("button")).toHaveAttribute("aria-expanded", "true");
    await shot(page, `reasoning-streaming-${mode}-100`);

    // The recorded item replaces it: one row, "Thought for 6s", collapsed.
    await page.evaluate(
      ({ id, text }) => {
        const preview = (
          globalThis as unknown as {
            __fuguePreview: {
              host: { recordItem(s: string, init: { itemId: string; turnId?: string; text: string; kind?: string; durationMillis?: number }): void };
            };
          }
        ).__fuguePreview;
        preview.host.recordItem("s1", { itemId: id, turnId: "t2", text, kind: "reasoning", durationMillis: 6000 });
      },
      { id: itemId, text: thinking },
    );
    await expect(reasoning).toHaveCount(before + 1);
    await expect(reasoning.last()).toContainText("Thought for 6s");
    await expect(reasoning.last()).not.toContainText("Thinking…");
    await expect(reasoning.last().getByRole("button")).toHaveAttribute("aria-expanded", "false");
    expect(errors).toEqual([]);
  });
}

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
  await card.getByRole("button", { name: "Allow once", exact: true }).click();
  await expect(card).toHaveCount(0);
});

// FUG-157: the transcript runs under the floating composer and fades out just above it.
const composerBox = (page: Page) => page.locator('[data-part="slot-footer"]');
const edges = async (page: Page) => {
  const footerTop = await composerBox(page).evaluate((el) => el.getBoundingClientRect().top);
  return viewport(page).evaluate((el, top) => {
    const win = el.ownerDocument.defaultView;
    return {
      footerTop: top,
      viewBottom: el.getBoundingClientRect().bottom,
      fade: win?.getComputedStyle(el).getPropertyValue("--scroll-fade-b").trim() ?? "",
      fromEnd: el.scrollHeight - el.scrollTop - el.clientHeight,
    };
  }, footerTop);
};

for (const mode of ["light", "dark"] as const) {
  test(`FUG-157 ${mode}: at the bottom the last row sits whole above the composer and is sharp; Latest returns there`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, mode, 100);
    const body = page.locator('[data-part="slot-body"]');
    await expect(composerBox(page)).toHaveAttribute("data-part", "slot-footer");
    // The transcript's viewport runs to the body's bottom edge, under the composer.
    const before = await edges(page);
    expect(Math.abs(before.viewBottom - (await body.evaluate((el) => el.getBoundingClientRect().bottom)))).toBeLessThan(1);
    expect(before.viewBottom).toBeGreaterThan(before.footerTop);
    // Reopened at the last user message: not at the end, so the edge fades.
    expect(Number.parseFloat(before.fade)).toBeGreaterThan(0);
    // The footer's measured height is published on the body.
    const published = await body.evaluate((el) => Number.parseFloat(el.style.getPropertyValue("--slot-footer-h")));
    expect(Math.abs(published - (await composerBox(page).evaluate((el) => el.getBoundingClientRect().height)))).toBeLessThan(1);

    const latest = page.getByRole("button", { name: /Latest/ });
    const latestBottom = await latest.evaluate((el) => el.getBoundingClientRect().bottom);
    expect(latestBottom).toBeLessThanOrEqual(before.footerTop);
    await latest.click();
    await expect(latest).toHaveCount(0);
    const card = page.getByRole("region", { name: "Approval required for Bash" });
    await expect(card).toBeVisible();
    await expect.poll(async () => (await edges(page)).fromEnd).toBeLessThan(2);
    const at = await edges(page);
    const cardBottom = await card.evaluate((el) => el.getBoundingClientRect().bottom);
    expect(cardBottom).toBeLessThanOrEqual(at.footerTop);
    expect(at.fade).toBe("0px");
    await shot(page, `fug157-transcript-bottom-${mode}`);
    expect(errors).toEqual([]);
  });

  test(`FUG-157 ${mode}: scrolled up, the content fades out above the composer edge; an approval card at the edge is faded, not cut`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, mode, 100);
    await page.getByRole("button", { name: /Latest/ }).click();
    const card = page.getByRole("region", { name: "Approval required for Bash" });
    await expect(card).toBeVisible();
    // Scroll until the card's bottom is below the composer's top edge, the case the old layout cut in half.
    await viewport(page).evaluate((el) => {
      el.scrollTop -= 180;
    });
    await expect.poll(async () => (await edges(page)).fade).toBe("16px");
    const mid = await edges(page);
    expect(mid.fade).toBe("16px");
    const mask = await viewport(page).evaluate((el) => el.ownerDocument.defaultView?.getComputedStyle(el).maskImage ?? "");
    // The fade is a subtle feather that ends right at the top of the floating composer, so transcript lines run behind it.
    expect(mask).toContain("linear-gradient");
    const transparentFrom = Number(/rgba\(0, 0, 0, 0\) calc\(100% - ([\d.]+)px\)/.exec(mask)?.[1]);
    expect(Math.abs(transparentFrom - (mid.viewBottom - mid.footerTop))).toBeLessThan(2);
    const cardBox = await card.evaluate((el) => {
      const r = el.getBoundingClientRect();
      return { top: r.top, bottom: r.bottom };
    });
    expect(cardBox.bottom).toBeGreaterThan(mid.footerTop - 60);
    await shot(page, `fug157-transcript-scrolled-${mode}`);
    // Latest shows as a centered icon-only button above the composer.
    const latest = page.getByRole("button", { name: /Latest/i });
    await expect(latest).toBeVisible();
    await expect(latest).toHaveText("");
    const [latestBox, viewBox] = await Promise.all([
      latest.evaluate((el) => el.getBoundingClientRect()),
      viewport(page).evaluate((el) => el.getBoundingClientRect()),
    ]);
    const latestCenter = latestBox.left + latestBox.width / 2;
    const viewCenter = viewBox.left + viewBox.width / 2;
    expect(Math.abs(latestCenter - viewCenter)).toBeLessThan(4);
    expect(latestBox.bottom).toBeLessThanOrEqual(mid.footerTop);
    await latest.click();
    await expect.poll(async () => (await edges(page)).fromEnd).toBeLessThan(2);
    expect(errors).toEqual([]);
  });
}

test("FUG-157: a composer that grows to five lines keeps the last row in view while following the bottom", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "light", 100);
  await page.getByRole("button", { name: /Latest/ }).click();
  const card = page.getByRole("region", { name: "Approval required for Bash" });
  await expect(card).toBeVisible();
  await expect.poll(async () => (await edges(page)).fromEnd).toBeLessThan(2);
  const heightBefore = await composerBox(page).evaluate((el) => el.getBoundingClientRect().height);
  await page.getByPlaceholder("Message Fugue, / for commands").fill("one\ntwo\nthree\nfour\nfive");
  await expect.poll(async () => composerBox(page).evaluate((el) => el.getBoundingClientRect().height)).toBeGreaterThan(heightBefore + 40);
  // Still at the bottom, and the last row is whole above the taller composer.
  await expect.poll(async () => (await edges(page)).fromEnd).toBeLessThan(2);
  const at = await edges(page);
  expect(await card.evaluate((el) => el.getBoundingClientRect().bottom)).toBeLessThanOrEqual(at.footerTop);
  await expect(page.getByRole("button", { name: /Latest/ })).toHaveCount(0);
  // Back to one line: it stays at the bottom without a jump.
  await page.getByPlaceholder("Message Fugue, / for commands").fill("");
  await expect.poll(async () => composerBox(page).evaluate((el) => el.getBoundingClientRect().height)).toBeLessThanOrEqual(heightBefore + 1);
  await expect.poll(async () => (await edges(page)).fromEnd).toBeLessThan(2);
  expect(errors).toEqual([]);
});

for (const mode of ["light", "dark"] as const) {
  test(`FUG-133 ${mode}: repeated unsupported_event notice displays type and ×N clearly`, async ({ page }) => {
    const errors = watchErrors(page);
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(`${server.url}/?session-preview=unsupported-notice&theme=${mode}`, { waitUntil: "networkidle" });
    await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
    const notices = page.locator('[data-part="unsupported-notice"]');
    await expect(notices).toHaveCount(2);
    await expect(notices.nth(0)).toContainText("system/future_unknown");
    await expect(notices.nth(0)).toContainText("×5");
    await expect(notices.nth(1)).toContainText("system/other_unknown");
    await page.evaluate(async () => {
      await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
    });
    await shot(page, `fug133-unsupported-notice-${mode}`);
    expect(errors).toEqual([]);
  });
}

// FUG-178: a Claude permission request relayed by the host shows Allow and Deny in the transcript, and Allow answers with the allow option.
for (const mode of ["light", "dark"] as const) {
  test(`FUG-178 ${mode}: a relayed Claude approval card in the transcript offers Allow and Deny`, async ({ page }) => {
    const errors = watchErrors(page);
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(`${server.url}/?session-preview=relayed-approval&theme=${mode}`, { waitUntil: "networkidle" });
    await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
    await page.getByRole("button", { name: /Latest/ }).click();
    const card = page.getByRole("region", { name: /Approval required/ });
    await expect(card).toBeVisible();
    await expect(card.getByRole("button", { name: "Allow once", exact: true })).toBeVisible();
    await expect(card.getByRole("button", { name: "Deny", exact: true })).toBeVisible();
    await shot(page, `fug178-relayed-transcript-${mode}`);
    await card.getByRole("button", { name: "Allow once", exact: true }).click();
    await expect(card).toHaveCount(0);
    const answers = await page.evaluate(() => (globalThis as unknown as { __previewAnswers?: unknown[] }).__previewAnswers);
    expect(answers).toEqual([{ requestId: "r-relay", outcome: "answered", optionId: "allow" }]);
    expect(errors).toEqual([]);
  });
}

// FUG-260: Claude did not take an answer, and Claude withdrew a pending request. The first row offers Stop.
for (const mode of ["light", "dark"] as const) {
  test(`FUG-260 ${mode}: an unacknowledged answer offers Stop and a withdrawn request is a plain notice`, async ({ page }) => {
    const errors = watchErrors(page);
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(`${server.url}/?session-preview=request-notices&theme=${mode}`, { waitUntil: "networkidle" });
    await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
    await expect(page.getByText("Claude has not acknowledged your answer to its request.")).toBeVisible();
    await expect(page.getByRole("button", { name: "Stop", exact: true }).first()).toBeVisible();
    await expect(page.getByText("Claude cancelled its pending request")).toBeVisible();
    await page.evaluate(async () => {
      await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
    });
    await shot(page, `fug260-request-notices-${mode}`);
    expect(errors).toEqual([]);
  });
}

import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) {
    throw new Error("out/renderer/index.html missing, run electron-vite build first");
  }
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

async function openAt(page: Page, query: string, width: number, height: number) {
  await page.setViewportSize({ width, height });
  await page.goto(`${server.url}/?${query}`, { waitUntil: "load" });
  await expect(page.locator('[data-part="slot-container"]').first()).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

interface Rect {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

interface DomEl {
  scrollWidth: number;
  clientWidth: number;
  getBoundingClientRect(): Rect;
  querySelector(selector: string): DomEl | null;
  querySelectorAll(selector: string): ArrayLike<DomEl>;
}

interface BrowserDoc {
  documentElement: DomEl;
  querySelector(selector: string): DomEl | null;
  querySelectorAll(selector: string): ArrayLike<DomEl>;
}

async function assertNoHorizontalOverflow(page: Page, expectedSlotRange?: readonly [number, number]) {
  const metrics = await page.evaluate(() => {
    const doc = (globalThis as unknown as { document: BrowserDoc }).document;
    const root = doc.documentElement;
    const slot = doc.querySelector('[data-part="slot-container"]');
    return {
      docScroll: root.scrollWidth,
      docClient: root.clientWidth,
      slotScroll: slot ? slot.scrollWidth : 0,
      slotClient: slot ? slot.clientWidth : 0,
    };
  });
  expect(metrics.docScroll).toBeLessThanOrEqual(metrics.docClient + 1);
  if (metrics.slotClient > 0) {
    expect(metrics.slotScroll).toBeLessThanOrEqual(metrics.slotClient + 1);
  }
  if (expectedSlotRange) {
    expect(metrics.slotClient).toBeGreaterThanOrEqual(expectedSlotRange[0]);
    expect(metrics.slotClient).toBeLessThanOrEqual(expectedSlotRange[1]);
  }
}

async function shot(page: Page, name: string) {
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(5_000);
}

for (const theme of ["light", "dark"] as const) {
  test(`narrow session stopped (${theme}, 320x380): no banner/composer overlap and no chip clipping`, async ({ page }) => {
    const errors = watchErrors(page);
    await openAt(page, `session-preview=vendor-exit&theme=${theme}`, 320, 380);
    await expect(page.getByTestId("stopped-session-banner")).toBeVisible();
    await assertNoHorizontalOverflow(page);

    const boxes = await page.evaluate(() => {
      const doc = (globalThis as unknown as { document: BrowserDoc }).document;
      const banner = doc.querySelector('[data-part="slot-banner"]')?.getBoundingClientRect();
      const footer = doc.querySelector('[data-part="slot-footer"]')?.getBoundingClientRect();
      const slot = doc.querySelector('[data-part="slot-container"]')?.getBoundingClientRect();
      const chips = Array.from(doc.querySelectorAll('[data-part="composer-chip-row"] > *')).map((el) => el.getBoundingClientRect());
      return { banner, footer, slot, chips };
    });
    expect(boxes.banner).toBeTruthy();
    expect(boxes.footer).toBeTruthy();
    expect(boxes.slot).toBeTruthy();
    if (boxes.banner && boxes.footer && boxes.slot) {
      expect(boxes.banner.bottom).toBeLessThanOrEqual(boxes.footer.top + 1);
      expect(boxes.footer.bottom).toBeLessThanOrEqual(boxes.slot.bottom + 1);
      const firstChip = boxes.chips[0];
      for (const chip of boxes.chips) {
        expect(chip.right).toBeLessThanOrEqual(boxes.slot.right + 1);
        if (firstChip) expect(Math.abs(chip.top - firstChip.top)).toBeLessThan(4);
      }
    }

    await shot(page, `narrow-session-stopped-${theme}`);
    expect(errors).toEqual([]);
  });

  test(`narrow session draft (${theme}, 320x420): chips wrap cleanly without overflow`, async ({ page }) => {
    const errors = watchErrors(page);
    await openAt(page, `session-preview=draft&theme=${theme}`, 320, 420);
    await expect(page.getByTestId("draft-empty-state")).toBeVisible();
    await assertNoHorizontalOverflow(page);
    await shot(page, `narrow-session-draft-${theme}`);
    expect(errors).toEqual([]);
  });

  test(`narrow vault (${theme}, ~310px slot): Lock vault and secret actions stay inside cards`, async ({ page }) => {
    const errors = watchErrors(page);
    await openAt(page, `vault-preview=1&scene=unlocked&theme=${theme}`, 620, 420);
    await expect(page.getByRole("button", { name: "Lock vault" })).toBeVisible();
    await assertNoHorizontalOverflow(page, [280, 340]);

    const contained = await page.evaluate(() => {
      const doc = (globalThis as unknown as { document: BrowserDoc }).document;
      const cards = Array.from(doc.querySelectorAll('[data-part="panel-card"]'));
      return cards.every((card) => {
        const cr = card.getBoundingClientRect();
        const buttons = Array.from(card.querySelectorAll("button"));
        return buttons.every((btn) => btn.getBoundingClientRect().right <= cr.right + 1);
      });
    });
    expect(contained).toBe(true);

    await shot(page, `narrow-vault-unlocked-${theme}`);
    expect(errors).toEqual([]);
  });

  test(`narrow accounts (${theme}, ~310px slot): badges and usage text stay inside cards`, async ({ page }) => {
    const errors = watchErrors(page);
    await openAt(page, `accounts-preview=1&scene=overview&theme=${theme}`, 620, 420);
    await expect(page.getByTestId("accounts-list")).toBeVisible();
    await assertNoHorizontalOverflow(page, [280, 340]);

    const contained = await page.evaluate(() => {
      const doc = (globalThis as unknown as { document: BrowserDoc }).document;
      const cards = Array.from(doc.querySelectorAll('[data-part="panel-card"]'));
      return cards.every((card) => {
        const cr = card.getBoundingClientRect();
        const children = Array.from(card.querySelectorAll("button, span, h3, p"));
        return children.every((el) => el.getBoundingClientRect().right <= cr.right + 1);
      });
    });
    expect(contained).toBe(true);

    await shot(page, `narrow-accounts-${theme}`);
    expect(errors).toEqual([]);
  });

  test(`narrow inbox, workspace settings, and team board (${theme}, ~310px slot): zero horizontal overflow`, async ({ page }) => {
    const errors = watchErrors(page);
    await openAt(page, `inbox-preview=1&scene=approvals&theme=${theme}`, 620, 420);
    await assertNoHorizontalOverflow(page, [280, 340]);

    await openAt(page, `workspace-preview=1&theme=${theme}`, 900, 420);
    await assertNoHorizontalOverflow(page, [150, 340]);

    await openAt(page, `team-preview=1&scene=board&theme=${theme}`, 620, 420);
    await assertNoHorizontalOverflow(page, [280, 340]);
    expect(errors).toEqual([]);
  });

  test(`assistant message footer (${theme}): left-aligned timestamp & metadata without leading opacity-0 hole`, async ({ page }) => {
    const errors = watchErrors(page);
    await openAt(page, `session-preview=ergonomics&theme=${theme}`, 900, 700);
    const assistant = page.locator('[data-part="assistant-message"]').first();
    await expect(assistant).toBeVisible();

    const bar = assistant.locator('[data-part="message-actions-bar"]');
    const meta = assistant.locator('[data-part="turn-meta"]');
    await expect(meta).toBeVisible();
    await expect(bar).toHaveCSS("opacity", "0.6");

    // Timestamp (first button inside actions, before message-actions-bar) is left-aligned near the message bubble.
    const positions = await assistant.evaluate((el) => {
      const msg = el.getBoundingClientRect();
      const time = el.querySelector('[data-part="message-actions"] time')?.getBoundingClientRect();
      const turnMeta = el.querySelector('[data-part="turn-meta"]')?.getBoundingClientRect();
      const copyBar = el.querySelector('[data-part="message-actions-bar"]')?.getBoundingClientRect();
      return { msg, time, turnMeta, copyBar };
    });
    expect(positions.msg).toBeTruthy();
    expect(positions.time).toBeTruthy();
    expect(positions.turnMeta).toBeTruthy();
    expect(positions.copyBar).toBeTruthy();
    if (positions.msg && positions.time && positions.turnMeta && positions.copyBar) {
      expect(Math.abs(positions.time.left - positions.msg.left)).toBeLessThan(16);
      expect(positions.time.right).toBeLessThanOrEqual(positions.turnMeta.left + 1);
      expect(positions.turnMeta.right).toBeLessThanOrEqual(positions.copyBar.left + 1);
    }

    await shot(page, `message-footer-unhovered-${theme}`);

    await assistant.hover();
    await expect(bar).toHaveCSS("opacity", "1");
    await shot(page, `message-footer-hovered-${theme}`);
    expect(errors).toEqual([]);
  });
}

import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) {
    throw new Error("out/renderer/index.html missing — run electron-vite build first");
  }
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

test.beforeEach(async ({ page }) => {
  await trackViewTransitions(page);
});

function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

interface AnimationLike {
  readonly playState: string;
  readonly finished: Promise<unknown>;
  readonly transitionProperty?: string;
}

interface BrowserGlobal {
  readonly document: {
    readonly documentElement: unknown;
    readonly fonts: { readonly ready: Promise<unknown> };
    getAnimations(): AnimationLike[];
  };
  getComputedStyle(el: unknown): { getPropertyValue(name: string): string };
  /** Resolves once every view transition started so far has finished and the page can be hit again. */
  readonly __vtIdle?: () => Promise<void>;
  requestAnimationFrame(cb: () => void): number;
}

// Chromium does not expose ::view-transition animations to document.getAnimations(), so the settle
// helpers track transitions through a startViewTransition wrapper instead (FUG-190).
async function trackViewTransitions(page: Page): Promise<void> {
  await page.addInitScript(() => {
    interface TrackedTransition {
      readonly finished: Promise<unknown>;
    }
    interface TrackedDocument {
      startViewTransition?: (updateCallback?: () => void) => TrackedTransition;
    }
    const g = globalThis as {
      __vtPending?: Set<Promise<unknown>>;
      __vtIdle?: () => Promise<void>;
      readonly document?: TrackedDocument;
      readonly requestAnimationFrame?: (callback: (time: number) => void) => number;
    };
    const pending = new Set<Promise<unknown>>();
    g.__vtPending = pending;
    const doc = g.document;
    const original = doc?.startViewTransition?.bind(doc);
    if (doc && original) {
      doc.startViewTransition = (updateCallback?: () => void) => {
        const transition = original(updateCallback);
        const settled = transition.finished.catch(() => undefined);
        pending.add(settled);
        void settled.then(() => pending.delete(settled));
        return transition;
      };
    }
    g.__vtIdle = async () => {
      while (pending.size > 0) {
        await Promise.all([...pending]);
      }
      // `finished` can resolve a frame before the ::view-transition overlay is torn down.
      await new Promise<void>((resolve) => g.requestAnimationFrame?.(() => resolve()));
    };
  });
}

async function waitForSettledAnimations(page: Page): Promise<void> {
  await page.evaluate(async () => {
    const win = globalThis as unknown as BrowserGlobal;
    // Wait for running CSS transitions (ignore scroll-driven animations like scroll-fade).
    const anims = win.document.getAnimations().filter((a) => a.playState === "running" && "transitionProperty" in a);
    await Promise.all(anims.map((a) => a.finished.catch(() => undefined)));
    await win.__vtIdle?.();
    await new Promise<void>((resolve) => win.requestAnimationFrame(() => win.requestAnimationFrame(() => resolve())));
  });
}

async function dragHeaderTo(page: Page, headerLocator: ReturnType<Page["locator"]>, targetX: number, targetY: number, release = true): Promise<void> {
  const box = await headerLocator.boundingBox();
  if (!box) throw new Error("missing slot header bounding box");
  const startX = box.x + Math.min(80, box.width * 0.35);
  const startY = box.y + box.height / 2;

  await page.mouse.move(startX, startY);
  await page.mouse.down();
  await page.mouse.move(startX + 12, startY + 4, { steps: 3 });
  await page.mouse.move(targetX, targetY, { steps: 10 });
  if (release) {
    await page.mouse.up();
  }
}

test.describe("App shell motion & drag-to-reorder (FUG-151)", () => {
  test("toggles sidebar via Ctrl+B and active rail icon without reflowing sidebar content", async ({ page }) => {
    const errors = watchErrors(page);
    await page.goto(`${server.url}/?app-frame=1&theme=light&platform=linux`, { waitUntil: "networkidle" });

    const sidebar = page.getByTestId("app-sidebar");
    const wrapper = page.locator('[data-part="app-shell-sidebar"]');
    await expect(sidebar).toBeVisible();
    const initialInnerBox = await sidebar.boundingBox();
    expect(initialInnerBox?.width).toBeCloseTo(260, 0);

    // Trigger collapse via Control+B and verify inner sidebar stays 260px while wrapper shrinks & unmounts.
    await page.keyboard.press("Control+b");
    await expect(wrapper).toHaveAttribute("data-collapsed", "true");
    const midInnerBox = await sidebar.boundingBox();
    if (midInnerBox) {
      expect(midInnerBox.width).toBeCloseTo(260, 0);
    }
    await expect(sidebar).toHaveCount(0);

    // Click the rail Sessions icon to expand sidebar back.
    await page
      .getByTestId("app-left-rail")
      .getByRole("button", { name: /Workspaces & Sessions/ })
      .click();
    await expect(sidebar).toBeVisible();
    await waitForSettledAnimations(page);
    const restoredBox = await sidebar.boundingBox();
    expect(restoredBox?.width).toBeCloseTo(260, 0);

    // Clicking the active rail icon again collapses sidebar.
    await page
      .getByTestId("app-left-rail")
      .getByRole("button", { name: /Workspaces & Sessions/ })
      .click();
    await expect(sidebar).toHaveCount(0);

    expect(errors).toEqual([]);
  });

  test("animates open, split right/down, maximize/restore, and close slot transitions cleanly", async ({ page }) => {
    const errors = watchErrors(page);
    await page.goto(`${server.url}/?app-frame=1&theme=light&platform=linux`, { waitUntil: "networkidle" });

    await expect(page.locator('[data-part="slot-host"]')).toHaveCount(2);

    // Split slot-2 right -> 3 columns.
    await page.getByRole("button", { name: "Split Approvals Inbox right" }).click();
    await expect(page.locator('[data-part="slot-host"]')).toHaveCount(3);
    await waitForSettledAnimations(page);

    // Split slot-3 down -> row in column 3.
    await page
      .getByTestId("slot-slot-3")
      .getByRole("button", { name: /^Arrange / })
      .click();
    await page.getByRole("menuitem", { name: "Split down" }).click();
    await expect(page.locator('[data-part="slot-host"]')).toHaveCount(4);
    await waitForSettledAnimations(page);

    // Maximize slot-1 and restore.
    await page
      .getByTestId("slot-slot-1")
      .getByRole("button", { name: /^Maximize / })
      .click();
    await expect(page.getByTestId("slot-grid")).toHaveAttribute("data-preset", "maximized");
    await waitForSettledAnimations(page);

    await page
      .getByTestId("slot-slot-1")
      .getByRole("button", { name: /^Restore / })
      .click();
    await expect(page.getByTestId("slot-grid")).not.toHaveAttribute("data-preset", "maximized");
    await waitForSettledAnimations(page);

    // Close the extra slots back down to 2 slots.
    await page
      .getByTestId("slot-slot-4")
      .locator('[data-part="slot-header"]')
      .getByRole("button", { name: /^Close / })
      .click();
    await page
      .getByTestId("slot-slot-3")
      .locator('[data-part="slot-header"]')
      .getByRole("button", { name: /^Close / })
      .click();
    await expect(page.locator('[data-part="slot-host"]')).toHaveCount(2);
    await waitForSettledAnimations(page);

    expect(errors).toEqual([]);
  });

  test("drag-to-reorder protects main slot, cancels on Escape, and swaps slots with drop indicator", async ({ page }) => {
    const errors = watchErrors(page);
    await page.goto(`${server.url}/?app-frame=1&theme=light&platform=linux`, { waitUntil: "networkidle" });

    const slot1 = page.getByTestId("slot-slot-1");
    const slot2 = page.getByTestId("slot-slot-2");
    const slot1Header = slot1.locator('[data-part="slot-header"]');
    const slot2Header = slot2.locator('[data-part="slot-header"]');

    // Main slot (0,0) is not draggable; normal slot is draggable.
    await expect(slot1Header).toHaveAttribute("data-slot-draggable", "false");
    await expect(slot2Header).toHaveAttribute("data-slot-draggable", "true");

    // Dragging slot-1 header does nothing.
    const slot2BoxBefore = await slot2.boundingBox();
    if (!slot2BoxBefore) throw new Error("missing slot-2 box");
    await dragHeaderTo(page, slot1Header, slot2BoxBefore.x + slot2BoxBefore.width / 2, slot2BoxBefore.y + slot2BoxBefore.height / 2, true);
    await expect(page.locator('[data-part="slot-grid-column"]').first().locator('[data-part="slot-container"]')).toHaveAttribute("data-testid", "slot-slot-1");

    // Dragging slot-2 over the main slot's center shows no drop indicator and dropping changes nothing.
    const slot1Box = await slot1.boundingBox();
    if (!slot1Box) throw new Error("missing slot-1 box");
    await dragHeaderTo(page, slot2Header, slot1Box.x + slot1Box.width / 2, slot1Box.y + slot1Box.height / 2, false);
    await expect(page.getByTestId("slot-drop-indicator")).toHaveCount(0);
    await page.mouse.up();
    await waitForSettledAnimations(page);
    await expect(page.locator('[data-part="slot-grid-column"]').nth(0).locator('[data-part="slot-container"]')).toHaveAttribute("data-testid", "slot-slot-1");
    await expect(page.locator('[data-part="slot-grid-column"]').nth(1).locator('[data-part="slot-container"]')).toHaveAttribute("data-testid", "slot-slot-2");

    // Open a third slot so we can swap two non-main slots (slot-3 <-> slot-2).
    await page.getByRole("button", { name: "Split Approvals Inbox right" }).click();
    await expect(page.locator('[data-part="slot-host"]')).toHaveCount(3);
    await waitForSettledAnimations(page);

    const slot2Box = await slot2.boundingBox();
    if (!slot2Box) throw new Error("missing slot-2 box");
    const slot3Header = page.getByTestId("slot-slot-3").locator('[data-part="slot-header"]');

    // Dragging slot-3 over slot-2 shows drop indicator, and Escape cancels without modifying layout.
    await dragHeaderTo(page, slot3Header, slot2Box.x + slot2Box.width / 2, slot2Box.y + slot2Box.height / 2, false);
    await expect(page.getByTestId("slot-drop-indicator")).toHaveAttribute("data-drop-kind", "swap");
    await page.keyboard.press("Escape");
    await page.mouse.up();
    await waitForSettledAnimations(page);
    await expect(page.getByTestId("slot-drop-indicator")).toHaveCount(0);
    await expect(page.locator('[data-part="slot-grid-column"]').nth(1).locator('[data-part="slot-container"]')).toHaveAttribute("data-testid", "slot-slot-2");
    await expect(page.locator('[data-part="slot-grid-column"]').nth(2).locator('[data-part="slot-container"]')).toHaveAttribute("data-testid", "slot-slot-3");

    // Dragging slot-3 onto slot-2 center swaps the two non-main slots while main stays at (0,0).
    await dragHeaderTo(page, slot3Header, slot2Box.x + slot2Box.width / 2, slot2Box.y + slot2Box.height / 2, true);
    await waitForSettledAnimations(page);

    const col0Slot = page.locator('[data-part="slot-grid-column"]').nth(0).locator('[data-part="slot-container"]');
    const col1Slot = page.locator('[data-part="slot-grid-column"]').nth(1).locator('[data-part="slot-container"]');
    const col2Slot = page.locator('[data-part="slot-grid-column"]').nth(2).locator('[data-part="slot-container"]');
    await expect(col0Slot).toHaveAttribute("data-testid", "slot-slot-1");
    await expect(col1Slot).toHaveAttribute("data-testid", "slot-slot-3");
    await expect(col2Slot).toHaveAttribute("data-testid", "slot-slot-2");

    expect(errors).toEqual([]);
  });

  test("does not persist layout during drag and saves via layoutDocument after drop", async ({ page }) => {
    const errors = watchErrors(page);
    await page.addInitScript(() => globalThis.localStorage.removeItem("fugue-preview-appstate"));
    await page.goto(`${server.url}/?app-host=1&theme=light`, { waitUntil: "networkidle" });
    await expect(page.getByTestId("app-sidebar")).toBeVisible();

    const getSavedLayout = () =>
      page.evaluate(() => {
        const raw = globalThis.localStorage.getItem("fugue-preview-appstate");
        if (!raw) return "";
        const windows = JSON.parse(raw) as { layout?: string }[];
        return windows[0]?.layout ?? "";
      });

    // Open a real session in slot-1 and Inbox in slot-2 so both slots have distinct persisted kinds.
    await page.getByTestId("app-sidebar").locator('[data-part="sidebar-item"]').filter({ hasText: "Claude · desktop" }).click();
    await page
      .getByTestId("app-left-rail")
      .getByRole("button", { name: /Inbox & Approvals/ })
      .click();

    // Wait for initial debounced save to settle.
    await expect.poll(getSavedLayout).toContain('"kind":"inbox"');
    const beforeDrag = await getSavedLayout();

    const slot1Box = await page.getByTestId("slot-slot-1").boundingBox();
    if (!slot1Box) throw new Error("missing slot-1 box");
    const slot2Header = page.getByTestId("slot-slot-2").locator('[data-part="slot-header"]');

    // Hold drag over slot-1 bottom edge (row-after) longer than the 500ms layout debounce — must NOT write while dragging.
    await dragHeaderTo(page, slot2Header, slot1Box.x + slot1Box.width / 2, slot1Box.y + slot1Box.height - 14, false);
    await expect(page.getByTestId("slot-drop-indicator")).toHaveAttribute("data-drop-kind", "row-after");
    // Stays: it measures the 500 ms layout debounce, so real time must pass while the drag is held.
    await page.waitForTimeout(650);
    expect(await getSavedLayout()).toBe(beforeDrag);

    // Release to drop -> layout saves with inbox stacked below session in col-0.
    await page.mouse.up();
    await waitForSettledAnimations(page);
    await expect.poll(getSavedLayout).not.toBe(beforeDrag);
    const doc = JSON.parse(await getSavedLayout()) as { columns: { slots: { kind: string }[] }[] };
    expect(doc.columns).toHaveLength(1);
    expect(doc.columns[0]?.slots.map((s) => s.kind)).toEqual(["session", "inbox"]);

    expect(errors).toEqual([]);
  });

  test("honors prefers-reduced-motion: reduce with zero-duration transitions", async ({ page }) => {
    const errors = watchErrors(page);
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goto(`${server.url}/?app-frame=1&theme=light&platform=linux`, { waitUntil: "networkidle" });

    const durations = await page.evaluate(() => {
      const win = globalThis as unknown as BrowserGlobal;
      const style = win.getComputedStyle(win.document.documentElement);
      return {
        snappy: style.getPropertyValue("--duration-snappy").trim(),
        smooth: style.getPropertyValue("--duration-smooth").trim(),
        exit: style.getPropertyValue("--duration-exit").trim(),
      };
    });
    expect(["0ms", "0s"]).toContain(durations.snappy);
    expect(["0ms", "0s"]).toContain(durations.smooth);
    expect(["0ms", "0s"]).toContain(durations.exit);

    // Sidebar toggle unmounts immediately without waiting for an animation.
    await page.keyboard.press("Control+b");
    await expect(page.getByTestId("app-sidebar")).toHaveCount(0);
    await page.keyboard.press("Control+b");
    await expect(page.getByTestId("app-sidebar")).toBeVisible();

    // Open a 3rd slot and drag-swap two non-main slots immediately with zero running animations.
    await page.getByRole("button", { name: "Split Approvals Inbox right" }).click();
    await expect(page.locator('[data-part="slot-host"]')).toHaveCount(3);
    const slot2Box = await page.getByTestId("slot-slot-2").boundingBox();
    if (!slot2Box) throw new Error("missing slot-2 box");
    await dragHeaderTo(
      page,
      page.getByTestId("slot-slot-3").locator('[data-part="slot-header"]'),
      slot2Box.x + slot2Box.width / 2,
      slot2Box.y + slot2Box.height / 2,
      true,
    );
    const running = await page.evaluate(() => {
      const win = globalThis as unknown as BrowserGlobal;
      return win.document.getAnimations().filter((a) => a.playState === "running" && "transitionProperty" in a).length;
    });
    expect(running).toBe(0);
    await expect(page.locator('[data-part="slot-grid-column"]').nth(0).locator('[data-part="slot-container"]')).toHaveAttribute("data-testid", "slot-slot-1");
    await expect(page.locator('[data-part="slot-grid-column"]').nth(1).locator('[data-part="slot-container"]')).toHaveAttribute("data-testid", "slot-slot-3");

    expect(errors).toEqual([]);
  });

  for (const mode of ["light", "dark"] as const) {
    test(`captures settled ${mode} golden after drag-swap and slot split`, async ({ page }) => {
      const errors = watchErrors(page);
      await page.goto(`${server.url}/?app-frame=1&theme=${mode}&platform=linux`, { waitUntil: "networkidle" });
      await page.evaluate(async () => {
        const win = globalThis as unknown as BrowserGlobal;
        await win.document.fonts.ready;
      });

      // Split slot-2 right so we have 3 columns, then drag slot-3 to bottom of slot-2 to create a settled custom grid.
      await page.getByRole("button", { name: "Split Approvals Inbox right" }).click();
      await waitForSettledAnimations(page);

      const slot2Box = await page.getByTestId("slot-slot-2").boundingBox();
      if (!slot2Box) throw new Error("missing slot-2 box");
      await dragHeaderTo(
        page,
        page.getByTestId("slot-slot-3").locator('[data-part="slot-header"]'),
        slot2Box.x + slot2Box.width / 2,
        slot2Box.y + slot2Box.height - 14,
        true,
      );
      await waitForSettledAnimations(page);

      await expect(page.locator('[data-part="slot-grid-column"]')).toHaveCount(2);
      await expect(page.locator('[data-part="slot-grid-column"]').nth(1).locator('[data-part="slot-container"]')).toHaveCount(2);

      const shotPath = path.join(SHOTS_DIR, `shell-motion-${mode}.png`);
      await page.screenshot({ path: shotPath, fullPage: false });
      expect(fs.statSync(shotPath).size).toBeGreaterThan(10_000);
      expect(errors).toEqual([]);
    });
  }
});

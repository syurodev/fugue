import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-175: a session slot dropped into a place of another height must keep its transcript rows
// stacked: the slot FLIP moves it with a translate and row measurement ignores transforms.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

test.beforeEach(async ({ page }) => {
  await trackViewTransitions(page);
});

interface BrowserGlobal {
  readonly document: {
    readonly fonts: { readonly ready: Promise<unknown> };
    getAnimations(): { readonly playState: string; readonly finished: Promise<unknown> }[];
  };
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

async function settle(page: Page): Promise<void> {
  await page.evaluate(async () => {
    const win = globalThis as unknown as BrowserGlobal;
    await Promise.all(
      win.document
        .getAnimations()
        // Wait for running CSS transitions (ignore scroll-driven animations like scroll-fade).
        .filter((a) => a.playState === "running" && "transitionProperty" in a)
        .map((a) => a.finished.catch(() => undefined)),
    );
    await win.__vtIdle?.();
    await win.document.fonts.ready;
    await new Promise<void>((resolve) => win.requestAnimationFrame(() => win.requestAnimationFrame(() => resolve())));
  });
}

interface Box {
  readonly top: number;
  readonly bottom: number;
}

async function rowBoxes(page: Page): Promise<Box[]> {
  return page
    .getByTestId("slot-slot-1")
    .locator("[data-part='virtual-list-inner'] [data-index]")
    .evaluateAll((els) =>
      els
        .map((el) => ({ index: Number(el.getAttribute("data-index")), rect: el.getBoundingClientRect() }))
        .sort((a, b) => a.index - b.index)
        .map(({ rect }) => ({ top: rect.top, bottom: rect.bottom })),
    );
}

function expectStacked(boxes: readonly Box[]): void {
  expect(boxes.length).toBeGreaterThan(3);
  for (let i = 1; i < boxes.length; i++) {
    const prev = boxes[i - 1];
    const next = boxes[i];
    if (!prev || !next) continue;
    // No overlap, and no gap from an inflated measurement either: rows are contiguous.
    expect(next.top, `row ${i} starts where row ${i - 1} ends`).toBeGreaterThanOrEqual(prev.bottom - 1);
    expect(next.top, `row ${i} leaves no gap after row ${i - 1}`).toBeLessThanOrEqual(prev.bottom + 1);
  }
}

for (const mode of ["light", "dark"] as const) {
  test(`keeps ${mode} transcript rows apart after the slot is dropped into a row`, async ({ page }) => {
    await page.addInitScript(() => globalThis.localStorage.removeItem("fugue-preview-appstate"));
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(`${server.url}/?app-host=1&theme=${mode}`, { waitUntil: "networkidle" });
    await page.getByTestId("app-sidebar").locator('[data-part="sidebar-item"]').filter({ hasText: "Claude · desktop" }).click();
    await page
      .getByTestId("app-left-rail")
      .getByRole("button", { name: /Inbox & Approvals/ })
      .click();
    await expect(page.getByTestId("slot-slot-2")).toBeVisible();
    await expect(page.getByTestId("slot-slot-1").locator("[data-part='virtual-list-inner'] [data-index]").first()).toBeVisible();
    await settle(page);
    expectStacked(await rowBoxes(page));

    // Drop the inbox under the session: the session slot halves in height while it animates.
    const box = await page.getByTestId("slot-slot-1").boundingBox();
    if (!box) throw new Error("missing slot-1 box");
    const header = page.getByTestId("slot-slot-2").locator('[data-part="slot-header"]');
    const h = await header.boundingBox();
    if (!h) throw new Error("missing slot-2 header box");
    await page.mouse.move(h.x + Math.min(80, h.width * 0.35), h.y + h.height / 2);
    await page.mouse.down();
    await page.mouse.move(h.x + 90, h.y + 8, { steps: 3 });
    await page.mouse.move(box.x + box.width / 2, box.y + box.height - 14, { steps: 10 });
    await expect(page.getByTestId("slot-drop-indicator")).toHaveAttribute("data-drop-kind", "row-after");
    await page.mouse.up();
    await settle(page);

    await expect(page.locator('[data-part="slot-grid-column"]')).toHaveCount(1);
    const after = await page.getByTestId("slot-slot-1").boundingBox();
    expect(after?.height).toBeLessThan(box.height * 0.7);
    expectStacked(await rowBoxes(page));

    await page.screenshot({ path: path.join(SHOTS_DIR, `slot-drop-rows-${mode}.png`) });
  });
}

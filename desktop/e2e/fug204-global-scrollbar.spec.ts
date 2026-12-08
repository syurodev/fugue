import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-204: one global slim scrollbar. The guard asserts that a container created at runtime, with no class,
// gets the global style; the goldens show transcript, Approvals Inbox and sidebar scrolled and hovered.

// Headless Chromium hides scrollbars by default; keep them so the style under test is really drawn.
test.use({ launchOptions: { ignoreDefaultArgs: ["--hide-scrollbars"] } });

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

interface DomLike {
  document: {
    body: { append(el: unknown): void };
    createElement(tag: string): {
      style: { cssText: string };
      textContent: string;
      offsetWidth: number;
      clientWidth: number;
      remove(): void;
    };
    querySelector(sel: string): unknown;
    fonts: { ready: Promise<unknown> };
  };
  getComputedStyle(
    el: unknown,
    pseudo?: string,
  ): { width: string; display: string; scrollbarWidth: string; scrollbarColor: string; borderTopLeftRadius: string };
}

async function openPreview(page: Page, query: string, mode: string, size = { width: 1280, height: 720 }): Promise<void> {
  await page.setViewportSize(size);
  await page.goto(`${server.url}/?${query}&theme=${mode}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as DomLike).document.fonts.ready;
  });
}

/** Marks the first element that really scrolls vertically in the scope (itself, a descendant, then an ancestor). */
async function markScroller(scope: Locator, id: string): Promise<Locator> {
  await scope.evaluate((root, mark) => {
    interface El {
      scrollHeight: number;
      clientHeight: number;
      parentElement: El | null;
      querySelectorAll(sel: string): Iterable<El>;
      setAttribute(name: string, value: string): void;
    }
    const style = (globalThis as unknown as { getComputedStyle(el: El): { overflowY: string } }).getComputedStyle;
    const scrolls = (el: El) => {
      const oy = style(el).overflowY;
      return (oy === "auto" || oy === "scroll") && el.scrollHeight > el.clientHeight + 1;
    };
    const start = root as unknown as El;
    let found: El | null = scrolls(start) ? start : (Array.from(start.querySelectorAll("*")).find(scrolls) ?? null);
    for (let el = start.parentElement; !found && el; el = el.parentElement) if (scrolls(el)) found = el;
    if (!found) throw new Error("no vertically scrolling container in scope");
    found.setAttribute("data-fug204", mark);
  }, id);
  return scope.page().locator(`[data-fug204="${id}"]`);
}

async function shoot(page: Page, scroller: Locator, name: string, mode: string, barHover: boolean): Promise<void> {
  const box = await scroller.boundingBox();
  if (!box) throw new Error("scroller has no box");
  await scroller.evaluate((el) => {
    el.scrollTop = Math.round((el.scrollHeight - el.clientHeight) / 3);
  });
  // The pointer sits over the scroll area (faint thumb); for the bar shot it sits on the thumb (wider, stronger).
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(0, 40);
  await settle(page);
  if (barHover) {
    const thumbY = await scroller.evaluate((el) => {
      const ratio = el.clientHeight / el.scrollHeight;
      return el.getBoundingClientRect().top + (el.scrollTop / el.scrollHeight) * el.clientHeight + (ratio * el.clientHeight) / 2;
    });
    await page.mouse.move(box.x + box.width - 5, thumbY);
  }
  await settle(page);
  await page.screenshot({ path: path.join(SHOTS_DIR, `fug204-${name}-${barHover ? "bar" : "hover"}-${mode}.png`) });
}

test("a fresh overflow-auto element gets the global slim scrollbar with no class", async ({ page }) => {
  await openPreview(page, "session-preview=transcript", "light");
  const probe = await page.evaluate(() => {
    const g = globalThis as unknown as DomLike;
    const el = g.document.createElement("div");
    el.style.cssText = "position:fixed;top:0;left:0;width:200px;height:100px;overflow:auto";
    el.textContent = "x";
    const tall = g.document.createElement("div");
    tall.style.cssText = "height:400px;width:50px";
    (el as unknown as { append(c: unknown): void }).append(tall);
    g.document.body.append(el);
    const bar = g.getComputedStyle(el, "::-webkit-scrollbar");
    const button = g.getComputedStyle(el, "::-webkit-scrollbar-button");
    const thumb = g.getComputedStyle(el, "::-webkit-scrollbar-thumb");
    const own = g.getComputedStyle(el);
    const out = {
      width: bar.width,
      buttonDisplay: button.display,
      thumbRadius: thumb.borderTopLeftRadius,
      scrollbarWidth: own.scrollbarWidth,
      scrollbarColor: own.scrollbarColor,
      gutter: el.offsetWidth - el.clientWidth,
    };
    el.remove();
    return out;
  });
  expect(probe.width).toBe("10px");
  expect(probe.buttonDisplay).toBe("none");
  expect(probe.thumbRadius).not.toBe("0px");
  // The standard properties must stay at their defaults: setting either disables every ::-webkit-scrollbar rule.
  expect(probe.scrollbarWidth).toBe("auto");
  expect(probe.scrollbarColor).toBe("auto");
  expect(probe.gutter).toBe(10);
});

test("Base UI's own hidden native scrollbar stays hidden", async ({ page }) => {
  await openPreview(page, "app-frame=1&platform=linux", "light", { width: 1280, height: 420 });
  const viewport = page.getByTestId("app-sidebar").locator('[data-slot="scroll-area-viewport"], [data-part="sidebar-body"]').first();
  await expect(viewport).toBeVisible();
  const hidden = await page.evaluate(() => {
    const g = globalThis as unknown as DomLike;
    const el = g.document.querySelector(".base-ui-disable-scrollbar");
    return el ? g.getComputedStyle(el, "::-webkit-scrollbar").display : "none";
  });
  expect(hidden).toBe("none");
});

for (const mode of ["light", "dark"] as const) {
  test(`goldens ${mode}: transcript, Approvals Inbox and sidebar scrolled and hovered`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));

    await openPreview(page, "session-preview=transcript", mode);
    const log = page.getByRole("log", { name: "Session transcript" });
    await expect(log).toBeVisible();
    const transcript = page.locator('[data-part="virtual-list-viewport"]');
    await markScroller(transcript, "transcript");
    await shoot(page, transcript, "transcript", mode, false);
    await shoot(page, transcript, "transcript", mode, true);

    await openPreview(page, "inbox-preview=1&scene=approvals", mode, { width: 1280, height: 420 });
    const inbox = await markScroller(page.getByTestId("inbox-list"), "inbox");
    await shoot(page, inbox, "inbox", mode, false);
    await shoot(page, inbox, "inbox", mode, true);

    await openPreview(page, "app-frame=1&platform=linux", mode, { width: 1280, height: 360 });
    const sidebarScope = page.getByTestId("app-sidebar");
    await expect(sidebarScope).toBeVisible();
    const sidebar = await markScroller(sidebarScope, "sidebar");
    await shoot(page, sidebar, "sidebar", mode, false);
    await shoot(page, sidebar, "sidebar", mode, true);

    expect(errors).toEqual([]);
  });
}

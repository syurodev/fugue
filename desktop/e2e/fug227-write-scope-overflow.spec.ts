import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-227: a task with 25 long write-scope paths must not overflow the proposal card at any slot width.
// The chips shorten from the front, fold past six, and the toggle works from the keyboard.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

interface Overflow {
  scrollWidth: number;
  clientWidth: number;
}

/** Every proposal container, from the card body down to each chip, must fit its own width. */
async function expectNoOverflow(page: Page) {
  for (const part of ["proposal-body", "proposal-tree", "proposal-node", "proposal-node-scope"]) {
    const boxes = await page
      .locator(`[data-part="${part}"]`)
      .evaluateAll((els) => els.map((el) => ({ scrollWidth: (el as unknown as Overflow).scrollWidth, clientWidth: (el as unknown as Overflow).clientWidth })));
    expect(boxes.length, part).toBeGreaterThan(0);
    for (const b of boxes) expect(b.scrollWidth, part).toBeLessThanOrEqual(b.clientWidth);
  }
  const chips = await page.locator('[data-task="backend"] [data-part="proposal-node-scope"] li > span').evaluateAll((els) =>
    els.map((el) => {
      const e = el as unknown as { scrollWidth: number; clientWidth: number; parentElement: { clientWidth: number } };
      return { chip: e.clientWidth, row: e.parentElement.clientWidth };
    }),
  );
  for (const c of chips) expect(c.chip).toBeLessThanOrEqual(c.row);
}

// The slot is the viewport minus the rail and the sidebar (314 px here), so the viewport is the slot plus that.
const FRAME = 314;

for (const width of [360, 1280]) {
  for (const theme of ["light", "dark"] as const) {
    test(`write scope folds and never overflows in a ${width}px slot (${theme})`, async ({ browser }) => {
      const context = await browser.newContext({ viewport: { width: width + FRAME, height: 960 }, deviceScaleFactor: 1 });
      const page = await context.newPage();
      const errors: string[] = [];
      page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
      page.on("console", (msg) => {
        if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
      });

      await page.goto(`${server.url}/?team-preview=1&scene=proposal-scope&theme=${theme}`, { waitUntil: "networkidle" });
      await page.evaluate(async () => {
        await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
      });
      const scope = page.locator('[data-task="backend"] [data-part="proposal-node-scope"]');
      const list = scope.getByRole("list", { name: "Write scope" });
      await expect(list).toBeVisible();
      const slot = await page
        .locator('[data-part="slot-container"]')
        .first()
        .evaluate((el) => (el as unknown as { clientWidth: number }).clientWidth);
      expect(Math.abs(slot - width)).toBeLessThanOrEqual(2);
      await settle(page);

      // Folded: six chips and the toggle; the full path is the accessible name and the title.
      await expect(list.getByRole("listitem")).toHaveCount(7);
      const first = list.getByRole("listitem").first().locator("span").first();
      await expect(first).toHaveAttribute("title", /^core\/src\/main\/java\/com\/finx\/fsapconfig\/core\/gateway\/ApiPolicyLookupService\.java$/);
      await expect(list.getByText("ApiPolicyLookupService.java").first()).toBeVisible();
      const toggle = scope.getByRole("button", { name: "+19 more" });
      await expect(toggle).toHaveAttribute("aria-expanded", "false");
      await expectNoOverflow(page);
      await page.screenshot({ path: path.join(SHOTS_DIR, `fug227-write-scope-${width}-folded-${theme}.png`) });

      // Keyboard: Enter expands, Space collapses.
      await toggle.focus();
      await page.keyboard.press("Enter");
      const expanded = scope.getByRole("button", { name: "Show fewer" });
      await expect(expanded).toHaveAttribute("aria-expanded", "true");
      await expect(list.getByRole("listitem")).toHaveCount(26);
      await settle(page);
      await expectNoOverflow(page);
      await page.screenshot({ path: path.join(SHOTS_DIR, `fug227-write-scope-${width}-expanded-${theme}.png`) });

      await page.keyboard.press("Space");
      await expect(scope.getByRole("button", { name: "+19 more" })).toHaveAttribute("aria-expanded", "false");
      await expect(list.getByRole("listitem")).toHaveCount(7);

      expect(errors).toEqual([]);
      await context.close();
    });
  }
}

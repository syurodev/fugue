import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-173: each vendor command's description in the slash menu row, against the in-page preview host.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

const PROMPT = "Message Fugue, / for commands";
const FULL_SWARM = /^\(Preview & Quota Heavy\) Run a swarm: several agents/;

async function open(page: Page, mode: string): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error" && !/Failed to load resource/.test(msg.text())) errors.push(`console.error: ${msg.text()}`);
  });
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?session-preview=transcript&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByPlaceholder(PROMPT)).toBeVisible();
  return errors;
}

const row = (page: Page, name: string) => page.getByRole("option").filter({ has: page.getByText(`/${name}`, { exact: true }) });
const descriptionOf = (page: Page, name: string) => row(page, name).locator("span").nth(1);

for (const mode of ["light", "dark"] as const) {
  test(`FUG-173 ${mode}: a row shows the vendor description muted and truncated on the right, the menu keeps its size, the tooltip has the full text`, async ({
    page,
  }) => {
    const errors = await open(page, mode);
    const input = page.getByPlaceholder(PROMPT);
    await input.focus();
    await input.pressSequentially("/");
    const menu = page.getByRole("listbox", { name: "Commands" });
    await expect(menu).toBeVisible();

    // A short description shows whole, on the right of its name.
    const compact = descriptionOf(page, "compact");
    await expect(compact).toHaveText("Free up context by summarizing the conversation so far");
    const nameBox = await page.getByText("/compact", { exact: true }).boundingBox();
    const descBox = await compact.boundingBox();
    expect(descBox && nameBox && descBox.x > nameBox.x + nameBox.width).toBe(true);
    await expect(compact).toHaveCSS("text-align", "right");
    const mutedColor = await compact.evaluate((el) => el.ownerDocument.defaultView?.getComputedStyle(el).color);
    const rowColor = await row(page, "compact").evaluate((el) => el.ownerDocument.defaultView?.getComputedStyle(el).color);
    expect(mutedColor).not.toBe(rowColor);

    // The long one is cut with an ellipsis on one line: its text overflows its box.
    const swarm = descriptionOf(page, "swarm");
    await expect(swarm).toHaveText(FULL_SWARM);
    expect(
      await swarm.evaluate((el) => el.scrollWidth > el.clientWidth && el.ownerDocument.defaultView?.getComputedStyle(el).textOverflow === "ellipsis"),
    ).toBe(true);

    // A command without a description is the name alone.
    await expect(row(page, "init").locator("span")).toHaveCount(1);

    // No row is taller than another and nothing overflows the menu sideways.
    const heights = await page.getByRole("option").evaluateAll((els) => els.map((el) => Math.round(el.getBoundingClientRect().height)));
    expect(new Set(heights).size).toBe(1);
    expect(await menu.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);

    // The menu keeps its width and left edge while typing filters it down to rows with and without text.
    const before = await menu.boundingBox();
    await input.pressSequentially("i");
    await expect(page.getByRole("option")).toHaveCount(3);
    const after = await menu.boundingBox();
    expect(after?.width).toBe(before?.width);
    expect(after?.x).toBe(before?.x);

    // Hovering a row with a description opens a tooltip with the full text.
    await input.fill("/");
    await row(page, "swarm").hover();
    const tooltip = page.locator(".z-tooltip");
    await expect(tooltip).toBeVisible();
    await expect(tooltip).toHaveText(/^\(Preview & Quota Heavy\) Run a swarm: several agents.*at the sa…$/);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug-173-slash-descriptions-tooltip-${mode}.png`) });
    await page.mouse.move(0, 0);

    // Keys still work with descriptions on screen: the hovered row is the highlight, the arrow moves on to
    // the next one, and Enter fills the command and nothing else.
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(input).toHaveValue("/init ");
    await input.fill("/");
    await expect(menu).toBeVisible();
    await page.mouse.move(0, 0);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug-173-slash-descriptions-${mode}.png`) });
    expect(errors).toEqual([]);
  });
}

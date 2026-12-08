import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-202: nested markdown and Mermaid with Preview | Raw, GFM alerts, task lists and KaTeX, in both themes.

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
  await page.setViewportSize({ width: 1280, height: 1900 });
  await page.goto(`${server.url}/?session-preview=rich-markdown&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await expect(page.locator('[data-part="mermaid"]').first()).toBeVisible({ timeout: 15_000 });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

const shot = async (page: Page, name: string) => {
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
};

for (const mode of ["light", "dark"] as const) {
  test(`FUG-202 ${mode}: nested markdown, alerts, tasks, math and Mermaid`, async ({ page, context }) => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    const problems: string[] = [];
    page.on("pageerror", (err) => problems.push(err.message));
    page.on("console", (msg) => {
      // Mermaid's own layout pass sets style attributes the CSP refuses; the SVG is built without them.
      const known = /mermaid|d3-selection/.test(msg.location().url);
      if (msg.type() === "error" && !known) problems.push(msg.text());
    });
    await open(page, mode);
    const md = page.locator('[data-part="markdown"]').first();

    // Nested markdown: Preview by default, with its own alert, task list and table.
    const nested = md.locator('[data-slot="code-block"]').first();
    await expect(nested.locator('[data-part="block-preview"] [data-alert="warning"]')).toBeVisible();
    await expect(nested.locator('[data-part="block-preview"] table')).toBeVisible();
    await expect(nested.getByRole("button", { name: "Preview" })).toHaveAttribute("aria-pressed", "true");

    // Alerts of every kind, task boxes, and math (inline and block) outside the fence.
    for (const kind of ["note", "tip", "important", "warning", "caution"]) {
      await expect(md.locator(`> div > [data-alert="${kind}"]`)).toHaveCount(1);
    }
    await expect(md.locator('input[type="checkbox"]:checked').first()).toBeVisible();
    await expect(md.locator(".katex").first()).toBeVisible();
    await expect(md.locator(".katex-display")).toHaveCount(1);
    await expect(md).toContainText("$100 and $HOME");

    // Mermaid: the valid diagram draws; the broken one falls back to Raw with a reason.
    const diagrams = md.locator('[data-slot="code-block"]').filter({ hasText: "mermaid" });
    await expect(diagrams.first().locator('[data-part="mermaid"] svg')).toBeVisible();
    await expect(diagrams.last().locator('[data-part="preview-error"]')).toBeVisible({ timeout: 15_000 });
    await expect(diagrams.last().locator('[data-part="view-toggle"] button').first()).toBeDisabled();
    await expect(diagrams.last().locator('[data-part="view-toggle"] button').first()).toHaveText("Preview unavailable");
    await shot(page, `fug202-rich-markdown-${mode}`);

    // Raw shows the source; Copy copies the markdown source whichever view is open.
    await nested.getByRole("button", { name: "Raw" }).click();
    await expect(nested.locator('[data-part="block-preview"]')).toHaveCount(0);
    await expect(nested).toContainText("# Retry policy");
    await nested.hover();
    await nested.getByRole("button", { name: "Copy" }).click();
    expect(
      await page.evaluate(() => (globalThis as unknown as { navigator: { clipboard: { readText(): Promise<string> } } }).navigator.clipboard.readText()),
    ).toContain("- [x] Cap attempts at three");
    await shot(page, `fug202-nested-raw-${mode}`);
    expect(problems).toEqual([]);
  });
}

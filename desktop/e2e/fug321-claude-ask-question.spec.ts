import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-321: a Claude AskUserQuestion renders as the same question card a Codex question gets: header, text, options, single or multi select, Other free text.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

for (const mode of ["light", "dark"] as const) {
  test(`FUG-321 ${mode}: the Claude question card shows both questions with headers and options`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(`${server.url}/?inbox-preview=1&scene=claude-ask&theme=${mode}`, { waitUntil: "networkidle" });
    await expect(page.getByTestId("inbox-list")).toBeVisible();
    await expect(page.getByText("Agent question")).toBeVisible();
    await expect(page.getByText("Format", { exact: true })).toBeVisible();
    await expect(page.getByText("How should I format the output?").first()).toBeVisible();
    await expect(page.getByText("Brief overview of key points")).toBeVisible();
    await expect(page.getByRole("textbox", { name: "Type your answer…" })).toBeVisible();
    await page.getByText("Summary", { exact: true }).click();
    await settle(page);
    const first = path.join(SHOTS_DIR, `fug321-claude-ask-question-1-${mode}.png`);
    await page.screenshot({ path: first });
    expect(fs.statSync(first).size).toBeGreaterThan(10_000);
    await page.getByRole("button", { name: "Next" }).click();
    await expect(page.getByText("Sections", { exact: true })).toBeVisible();
    await expect(page.getByText("Which sections should I include?").first()).toBeVisible();
    await page.getByText("Introduction", { exact: true }).click();
    await page.getByText("Conclusion", { exact: true }).click();
    await settle(page);
    const file = path.join(SHOTS_DIR, `fug321-claude-ask-question-2-${mode}.png`);
    await page.screenshot({ path: file });
    expect(fs.statSync(file).size).toBeGreaterThan(10_000);
    expect(errors).toEqual([]);
  });
}

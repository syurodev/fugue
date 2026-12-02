import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { RENDERER_DIR, startRendererServer } from "./rendererServer";

// The gap FUG-153 left: the frame ignores keys while an IME composes, and global keys are blocked while an overlay is open.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

test("the frame ignores a global key while the IME is composing, and handles it afterwards", async ({ page }) => {
  await page.goto(`${server.url}/?app-frame=1&theme=light&platform=linux`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("app-sidebar")).toBeVisible();
  await page.evaluate(() => {
    const target = (globalThis as unknown as { document: { body: { dispatchEvent(e: unknown): void } } }).document.body;
    const Ctor = (globalThis as unknown as { KeyboardEvent: new (type: string, init: object) => unknown }).KeyboardEvent;
    target.dispatchEvent(new Ctor("keydown", { key: "b", ctrlKey: true, isComposing: true, bubbles: true, cancelable: true }));
  });
  await expect(page.getByTestId("app-sidebar")).toBeVisible();
  await page.keyboard.press("Control+b");
  await expect(page.getByTestId("app-sidebar")).toHaveCount(0);
});

test("global keys are blocked while a menu is open", async ({ page }) => {
  await page.goto(`${server.url}/?app-frame=1&theme=light&platform=linux`, { waitUntil: "networkidle" });
  await page.getByRole("button", { name: "Arrange layout" }).first().click();
  await expect(page.getByRole("menu")).toBeVisible();
  await page.keyboard.press("Control+b");
  await expect(page.getByTestId("app-sidebar")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menu")).toHaveCount(0);
  await page.keyboard.press("Control+b");
  await expect(page.getByTestId("app-sidebar")).toHaveCount(0);
});

test("global keys are blocked while a dialog is open", async ({ page }) => {
  await page.goto(`${server.url}/?showcase=1&theme=light`, { waitUntil: "networkidle" });
  const trigger = page.getByRole("button", { name: /dialog/i }).first();
  await trigger.click();
  await expect(page.getByRole("dialog")).toBeVisible();
  const before = await page.locator("html").getAttribute("data-theme");
  await page.keyboard.press("Control+b");
  await expect(page.getByRole("dialog")).toBeVisible();
  expect(await page.locator("html").getAttribute("data-theme")).toBe(before);
});

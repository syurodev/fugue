import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-156 (host-api §5.4 v0.26, renderer §10.1, shell ES-04): local images in the transcript come from the
// host as bytes and are drawn from a blob: URL under the strict CSP; a path the host refuses shows alt text.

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
  test(`FUG-156 ${mode}: local images show from blob URLs and a refused path shows alt text and a short path`, async ({ page }: { page: Page }) => {
    const errors: string[] = [];
    const requests: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });
    page.on("request", (req) => requests.push(req.url()));
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(`${server.url}/?session-preview=local-images&theme=${mode}`, { waitUntil: "networkidle" });
    const markdown = page.locator('[data-part="assistant-message"] [data-part="markdown"]').first();
    await expect(markdown).toBeVisible();

    const images = markdown.locator('img[data-part="local-image"]');
    await expect(images).toHaveCount(2);
    for (const image of await images.all()) {
      await expect(image).toHaveAttribute("src", /^blob:/);
      await expect.poll(() => image.evaluate((el) => (el as unknown as { naturalWidth: number }).naturalWidth)).toBe(360);
    }
    const refused = markdown.locator('[data-part="local-image-fallback"][data-state="refused"]');
    await expect(refused).toHaveCount(1);
    await expect(refused).toContainText("[image: private notes");
    await expect(refused).toContainText("…/private/notes.png");
    // A path never becomes a request or an src.
    expect(requests.filter((url) => /latency\.png|fugue-shot|private|notes\.png/.test(url))).toEqual([]);
    expect(await markdown.locator("img").evaluateAll((els) => els.map((el) => el.getAttribute("src") ?? "").filter((src) => !src.startsWith("blob:")))).toEqual(
      [],
    );

    await page.evaluate(async () => {
      await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
    });
    await settle(page);
    const file = path.join(SHOTS_DIR, `fug156-local-images-${mode}.png`);
    await page.screenshot({ path: file });
    expect(fs.statSync(file).size).toBeGreaterThan(10_000);
    expect(errors).toEqual([]);
  });
}

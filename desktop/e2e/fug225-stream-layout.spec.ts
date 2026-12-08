import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-225: while a reply streams, the transcript must not gain or lose a scrollbar, so its text never re-wraps or
// moves sideways. Classic scrollbars take 10 px of width only while a container overflows.

// Headless Chromium hides scrollbars by default; keep them so the gutter under test is really there.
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

interface Sample {
  frame: number;
  content: number;
  viewport: number;
  left: number;
  width: number;
  chars: number;
}

interface Dom {
  document: { querySelector(sel: string): { clientWidth: number; getBoundingClientRect(): { left: number; width: number } } | null };
  requestAnimationFrame(cb: () => void): number;
  __fuguePreview: { host: { streamInto(s: string, i: string, t: string, baseRevision?: number): void } };
}

async function open(page: Page, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?session-preview=live-queued&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await settle(page);
}

/** The reply: long paragraphs, a code block whose line outgrows the row, then a table. */
function reply(): string {
  const words = "the guard rejects any path that climbs out of the workspace root before it reaches the filesystem".split(" ");
  const paragraphs = Array.from({ length: 6 }, (_, p) => `${words.map((w, i) => (i % 5 === p % 5 ? `**${w}**` : w)).join(" ")}, then it logs the attempt.`);
  const code = ["```go", `func guard(path string) bool { return ${'!strings.Contains(path, "..") && '.repeat(8)}true }`, "```"].join("\n");
  const table = [
    "| Attempt | Delay | Reason |",
    "| --- | --- | --- |",
    ...Array.from({ length: 8 }, (_, i) => `| ${i + 1} | ${i + 1}s | retry after a transient failure number ${i + 1} |`),
  ].join("\n");
  return [...paragraphs, code, table, "Done."].join("\n\n");
}

/** Pushes the reply a few characters per frame and samples the layout on every frame while text arrives. */
async function streamAndSample(page: Page, text: string): Promise<Sample[]> {
  return page.evaluate(
    (text) =>
      new Promise<Sample[]>((resolve) => {
        const g = globalThis as unknown as Dom;
        const samples: Sample[] = [];
        let chars = 0;
        let frame = 0;
        const tick = () => {
          chars = Math.min(text.length, chars + 6);
          g.__fuguePreview.host.streamInto("s1", "fug225-reply", text.slice(0, chars), 0);
          frame += 1;
          const inner = g.document.querySelector('[data-part="virtual-list-inner"]');
          const viewport = g.document.querySelector('[data-part="virtual-list-viewport"]');
          const row = g.document.querySelector('[data-part="assistant-message"][aria-busy="true"]');
          if (inner && viewport && row) {
            const box = row.getBoundingClientRect();
            samples.push({ frame, content: inner.clientWidth, viewport: viewport.clientWidth, left: box.left, width: box.width, chars });
          }
          if (chars < text.length) g.requestAnimationFrame(tick);
          else resolve(samples);
        };
        g.requestAnimationFrame(tick);
      }),
    text,
  );
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-225 ${mode}: the transcript content and the streaming row keep their width and left edge while text streams`, async ({ page }) => {
    await open(page, mode);
    const samples = await streamAndSample(page, reply());
    expect(samples.length).toBeGreaterThan(50);
    const first = samples[0];
    if (!first) throw new Error("no samples");
    // Every sampled frame matches the first one: no scrollbar came or went, nothing re-wrapped sideways.
    const moved = samples.filter((s) => s.content !== first.content || s.left !== first.left || s.width !== first.width || s.viewport !== first.viewport);
    expect(moved.slice(0, 3)).toEqual([]);

    await settle(page);
    await expect(page.locator('[data-part="assistant-message"][aria-busy="true"] table')).toBeVisible();
    const file = path.join(SHOTS_DIR, `fug225-stream-${mode}.png`);
    await page.screenshot({ path: file });
    expect(fs.statSync(file).size).toBeGreaterThan(10_000);
  });
}

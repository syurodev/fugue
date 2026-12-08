import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// DA-E13 (FUG-147): the team board (Channel, Members, Events, Trace and Tokens & cost) under the strict CSP, against the
// preview host in src/renderer/preview/teamPreview.tsx.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

const SCALES = [
  { label: "100", width: 1280, height: 900, deviceScaleFactor: 1 },
  { label: "125", width: 1024, height: 720, deviceScaleFactor: 1.25 },
] as const;

async function open(page: Page, theme: "light" | "dark") {
  await page.goto(`${server.url}/?team-preview=1&scene=board&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.locator('[data-part="team-board"]')).toBeVisible();
}

async function settled(page: Page) {
  // A tab indicator and a sheet animate for a moment; a shot taken inside it shows half a frame.
  await page.waitForFunction(() => {
    const doc = (globalThis as unknown as { document: { querySelector: (s: string) => { hasAttribute: (n: string) => boolean } | null } }).document;
    return doc.querySelector("[data-starting-style]") === null && doc.querySelector("[data-ending-style]") === null;
  });
  await settle(page);
}

async function shot(page: Page, name: string) {
  await settled(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

for (const scale of SCALES) {
  for (const theme of ["light", "dark"] as const) {
    test(`team board (${theme}, ${scale.label}%): Channel, Members, Events, Trace, Tokens & cost`, async ({ browser }) => {
      const context = await browser.newContext({ viewport: { width: scale.width, height: scale.height }, deviceScaleFactor: scale.deviceScaleFactor });
      const page = await context.newPage();
      const errors: string[] = [];
      page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
      page.on("console", (msg) => {
        if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
      });
      await open(page, theme);

      // The tree is on the canvas, with the summary bar and the zoom controls.
      await expect(page.locator('[data-part="agent-card"]')).toHaveCount(5);
      await expect(page.locator('[data-part="tree-summary"]')).toContainText("1 need you");
      await expect(page.locator('[data-part="tree-summary"]')).toContainText("1 failed");
      await expect(page.getByRole("button", { name: "Zoom in" })).toBeVisible();

      // Channel: the default dock tab, with the thread list and the lines.
      await expect(page.locator('[data-part="thread-list"]')).toBeVisible();
      await expect(page.getByText("Plan approved. Backend first").first()).toBeVisible();
      await expect(page.locator('[data-part="channel-composer"]')).toBeVisible();
      // The text of a message is drawn as text: a reference becomes a chip, never a link.
      await expect(page.locator('[data-part="channel-body"] a')).toHaveCount(0);
      await shot(page, `team-board-channel-${theme}-${scale.label}`);

      await page.getByRole("tab", { name: "Members" }).click();
      await expect(page.locator('[data-part="member-row"]')).toHaveCount(5);
      await shot(page, `team-board-members-${theme}-${scale.label}`);

      await page.getByRole("tab", { name: "Events" }).click();
      await expect(page.locator('[data-part="event-row"]')).toHaveCount(4);
      await expect(page.locator('[data-part="event-row"][data-kind="rate_limit"]')).toBeVisible();
      await shot(page, `team-board-events-${theme}-${scale.label}`);

      // Trace: one bar per agent, with the tool calls drawn inside it.
      await page.getByRole("tab", { name: "Trace" }).click();
      await expect(page.locator('[data-part="trace-row"]')).toHaveCount(5);
      await shot(page, `team-board-trace-${theme}-${scale.label}`);

      // Tokens & cost: one row per agent with its cost and the cost of its branch.
      await page.getByRole("tab", { name: "Tokens & cost" }).click();
      await expect(page.locator('[data-part="usage-row"]')).toHaveCount(5);
      await expect(page.locator('[data-part="usage-row"][data-task$="lead"]')).toContainText("$0.64");
      await expect(page.locator('[data-part="dock-summary"]')).toContainText("$1.11");
      await shot(page, `team-board-usage-${theme}-${scale.label}`);

      expect(errors).toEqual([]);
      await context.close();
    });
  }
}

test("a node opens the inspector in a sheet, and Close removes it", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  const page = await context.newPage();
  await open(page, "light");
  await page.locator('[data-part="agent-card"]', { hasText: "Specs" }).click();
  const inspector = page.locator('[data-part="agent-inspector"]');
  await expect(inspector).toBeVisible();
  await expect(inspector.getByText("Tests failed")).toBeVisible();
  await expect(inspector.getByText("$0.03")).toBeVisible();
  await expect(inspector.locator('[data-part="agent-tools"]')).toContainText("Bash");
  await shot(page, "team-board-inspector-light-100");
  await inspector.getByRole("button", { name: "Close" }).click();
  await expect(inspector).toHaveCount(0);
  await context.close();
});

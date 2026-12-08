import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// DA-E26 (FUG-171): Follow up on a done task, against the preview host in src/renderer/preview/teamPreview.tsx.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

async function open(page: Page, theme: "light" | "dark", state = "active") {
  await page.goto(`${server.url}/?team-preview=1&scene=followup&theme=${theme}&state=${state}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.locator('[data-part="team-board"]')).toBeVisible();
}

async function shot(page: Page, name: string) {
  await page.waitForFunction(() => {
    const doc = (globalThis as unknown as { document: { querySelector: (s: string) => unknown } }).document;
    return doc.querySelector("[data-starting-style]") === null && doc.querySelector("[data-ending-style]") === null;
  });
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

const card = (page: Page, id: string) => page.locator(`[data-part="agent-card"][data-task$=".${id}"]`);

for (const theme of ["light", "dark"] as const) {
  test(`follow up (${theme}): the box on a done card and the new follow-up cards`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
    const page = await context.newPage();
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });
    await open(page, theme);

    // Only done cards have the menu; a running card and the lead have none.
    await expect(page.getByRole("button", { name: /^Actions for/ })).toHaveCount(2);
    await expect(card(page, "lead").getByRole("button", { name: /^Actions for/ })).toHaveCount(0);

    // The follow-up cards say what they follow and how they ran.
    await expect(card(page, "docs.f1").locator('[data-part="follow-up-line"]')).toContainText("follow-up of Register");
    await expect(card(page, "docs.f1").locator('[data-part="follow-up-label"]')).toHaveText("same agent");
    await expect(card(page, "api.f1").locator('[data-part="follow-up-label"]')).toHaveText("new agent · old worktree has uncommitted changes");
    await shot(page, `follow-up-card-${theme}-100`);

    // The line selects the old task.
    await card(page, "api.f1")
      .getByRole("button", { name: /follow-up of Read model/ })
      .click();

    // The menu opens the box; the active team shows no final-review sentence.
    await card(page, "docs")
      .getByRole("button", { name: /^Actions for/ })
      .click();
    await page.getByRole("menuitem", { name: "Follow up" }).click();
    const box = page.locator('[data-part="follow-up-popover"]');
    await expect(box).toBeVisible();
    await expect(box.locator('[data-part="follow-up-notice"]')).toHaveCount(0);
    await expect(box.getByRole("button", { name: "Follow up" })).toBeDisabled();
    await box.getByLabel("Follow-up message").fill("Also list the new golden files 日本");
    await expect(box.locator('[data-part="follow-up-counter"]')).toHaveText("37 / 4096 bytes");
    await box.getByText("Write scope", { exact: true }).click();
    await expect(box.getByLabel("Write scope, one path per line")).toHaveValue("docs/verification.md");
    await shot(page, `follow-up-popover-${theme}-100`);
    expect(errors).toEqual([]);
    await context.close();
  });
}

test("final review says the team goes back to work; the inspector header has the button", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  const page = await context.newPage();
  await open(page, "light", "final_review");
  await card(page, "docs").click();
  const inspector = page.locator('[data-part="agent-inspector"]');
  await expect(inspector).toBeVisible();
  await inspector.getByRole("button", { name: "Follow up" }).click();
  await expect(page.locator('[data-part="follow-up-notice"]')).toHaveText("The team will go back to work; the lead receives this message");
  await context.close();
});

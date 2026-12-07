import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-184: the worker chip on an agy swarm's relayed approval (transcript card and Inbox card) and on
// its tool rows, in light and dark. The chip shows only the first 8 characters of the worker id.

const CHIP = "agy worker 3f2a9c1e";
const FULL_ID = "agy worker 3f2a9c1e-7b64-4d08-9e15-a0c2b7d4e6f1";

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

async function fontsReady(page: Page): Promise<void> {
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-184 ${mode}: the transcript labels worker tool rows and the relayed approval, not the coordinator's`, async ({ page }) => {
    const errors = watchErrors(page);
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(`${server.url}/?session-preview=agy-worker&theme=${mode}`, { waitUntil: "networkidle" });
    await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
    await page.getByRole("button", { name: /Latest/ }).click();
    await page
      .locator('[data-part="work-group"]')
      .first()
      .getByRole("button", { name: /Worked for/ })
      .click();
    await fontsReady(page);

    const chips = page.getByText(CHIP, { exact: true });
    // Two worker tool rows plus the approval card; the coordinator row has none.
    await expect(chips).toHaveCount(3);
    await expect(page.getByTitle(FULL_ID)).toHaveCount(3);
    const rows = page.locator('[data-part="tool-row"]');
    await expect(rows.filter({ hasText: CHIP })).toHaveCount(2);
    await expect(rows.filter({ hasText: "git status --short" })).not.toContainText("agy worker");
    // Never more of the id than the first 8 characters.
    await expect(page.getByText("7b64", { exact: false })).toHaveCount(0);

    const card = page.getByRole("region", { name: /Approval required/ });
    await expect(card.getByText(CHIP, { exact: true })).toBeVisible();
    await expect(card.getByRole("button", { name: "Allow once", exact: true })).toBeVisible();
    await expect(rows.filter({ hasText: CHIP }).first()).toBeVisible();
    // The virtual list re-measures after the group opens; shoot once the card sits below the last row.
    await expect
      .poll(async () => {
        const lastRow = await rows.last().boundingBox();
        const cardBox = await card.boundingBox();
        return lastRow !== null && cardBox !== null && cardBox.y >= lastRow.y + lastRow.height - 1;
      })
      .toBe(true);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug184-transcript-${mode}.png`) });
    expect(errors).toEqual([]);
  });

  test(`FUG-184 ${mode}: the Inbox card of a relayed worker approval carries the worker chip`, async ({ page }) => {
    const errors = watchErrors(page);
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(`${server.url}/?inbox-preview=1&scene=relayed-agy-worker&theme=${mode}&preset=1-up`, { waitUntil: "networkidle" });
    await fontsReady(page);
    await expect(page.getByTestId("inbox-list")).toBeVisible();
    const card = page.locator('[data-part="inbox-card"]');
    await expect(card.getByText(CHIP, { exact: true })).toBeVisible();
    await expect(card.getByTitle(FULL_ID)).toHaveCount(1);
    await expect(page.getByText("7b64", { exact: false })).toHaveCount(0);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug184-inbox-${mode}.png`) });
    expect(errors).toEqual([]);
  });
}

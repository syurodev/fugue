import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-237: a running multi-line command reads "Running" with a one-line title, its Background and Stop controls stay on the title line
// whether the row is open or closed, and the open shell card fills the row.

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
  await page.setViewportSize({ width: 1000, height: 640 });
  await page.goto(`${server.url}/?session-preview=running-command&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-237 ${mode}: the row reads Running, keeps its controls on the title line and fills the width`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, mode);

    const group = page.locator('[data-part="work-group"]');
    await expect(
      group
        .getByRole("button", {
          name: "Running git checkout ed945d9f^ -- core/src/main/java/com/example/billing/invoice/InvoiceCalculator.java core/src/main/java/com/example/billing/invoice/InvoiceRepository.java core/src/test/java/com/example/billing/invoice/InvoiceCalculatorTest.java",
        })
        .first(),
    ).toBeVisible();
    const row = page.locator('[data-part="tool-row"][data-verb="ran"]');
    await expect(row).toContainText("Running");
    await expect(row).not.toContainText("Ran ");
    const title = row.locator('[data-slot="trace-title"]');
    await expect(title).not.toContainText("\\");
    const header = row.locator('[data-part="tool-row-header"]');
    const controls = row.locator('[data-part="task-controls"]');
    await expect(controls.getByRole("button", { name: "Send task to background" })).toBeVisible();
    await expect(controls.getByRole("button", { name: "Stop task" })).toBeVisible();

    // Closed: the controls are on the title line.
    const closedHeader = await header.boundingBox();
    const closedControls = await controls.boundingBox();
    expect(closedHeader && closedControls && Math.abs(closedControls.y + closedControls.height / 2 - (closedHeader.y + closedHeader.height / 2)) < 2).toBe(
      true,
    );
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug237-running-command-closed-${mode}.png`) });

    // Open: the controls stay on the title line, and the shell card spans the row.
    await row.getByRole("button").first().press("Enter");
    const card = row.locator('[data-slot="code-block"]').first();
    await expect(card).toBeVisible();
    await settle(page);
    const rowBox = await row.boundingBox();
    const openHeader = await header.boundingBox();
    const openControls = await controls.boundingBox();
    const cardBox = await card.boundingBox();
    expect(openHeader && openControls && Math.abs(openControls.y + openControls.height / 2 - (openHeader.y + openHeader.height / 2)) < 2).toBe(true);
    expect(rowBox && cardBox && cardBox.x + cardBox.width >= rowBox.x + rowBox.width - 6).toBe(true);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug237-running-command-open-${mode}.png`) });
    expect(errors).toEqual([]);
  });
}

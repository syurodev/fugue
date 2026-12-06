import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// TH-E11 (FUG-81): team proposal work item chips (team header + per-task), unknown-project warning,
// C1-style search/add dropdown, and removal before approval.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

async function open(page: Page, theme: "light" | "dark") {
  await page.goto(`${server.url}/?team-preview=1&scene=proposal-workitems&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.locator('[data-part="proposal-tree"]')).toBeVisible();
}

async function shot(page: Page, name: string) {
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

for (const theme of ["light", "dark"] as const) {
  test(`team proposal work items (${theme}): chips, warning, search add & remove`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 960 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });

    await open(page, theme);

    const headerItems = page.locator('[data-part="proposal-work-items"]');
    await expect(headerItems.locator('[data-item-key="PROJ-123"]')).toBeVisible();
    await expect(headerItems.locator('[data-item-key="OPS-41"]')).toBeVisible();
    const unknownChip = headerItems.locator('[data-item-key="UNK-9"]');
    await expect(unknownChip).toBeVisible();
    await expect(unknownChip).toHaveAttribute("data-unknown-project", "true");
    await expect(unknownChip.getByText("Unknown project")).toBeVisible();

    const backendNode = page.locator('[data-part="proposal-node"][data-task="backend"]');
    await expect(backendNode.locator('[data-item-key="PROJ-118"]')).toBeVisible();
    const frontendNode = page.locator('[data-part="proposal-node"][data-task="frontend"]');
    await expect(frontendNode.locator('[data-item-key="PAY-7"]')).toBeVisible();

    await shot(page, `fug81-proposal-workitems-${theme}`);

    // Remove the unknown-project item from the team header.
    await page.getByRole("button", { name: "Remove work item UNK-9" }).click();
    await expect(headerItems.locator('[data-item-key="UNK-9"]')).toHaveCount(0);

    // Add PROJ-97 via the C1-style search dropdown.
    await page.getByTestId("team-add-work-item").click();
    const searchInput = page.getByPlaceholder("Search, or paste a Jira key or URL");
    await expect(searchInput).toBeVisible();
    await searchInput.fill("PROJ-97");
    await page.locator('[data-testid="proposal-work-item-option"][data-item-key="PROJ-97"]').click();
    await expect(headerItems.locator('[data-item-key="PROJ-97"]')).toBeVisible();

    // Remove per-task item PAY-7 on frontend node.
    await page.getByRole("button", { name: "Remove work item PAY-7" }).click();
    await expect(frontendNode.locator('[data-item-key="PAY-7"]')).toHaveCount(0);
    await expect(frontendNode.getByText("Edited", { exact: true })).toBeVisible();
    await expect(page.getByRole("button", { name: "Approve with edits" })).toBeVisible();

    await shot(page, `fug81-proposal-workitems-edited-${theme}`);

    expect(errors).toEqual([]);
    await context.close();
  });
}

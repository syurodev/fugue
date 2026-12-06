import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-203: structured MCP tool result renderers (DataTable, JsonTree, McpError) in light and dark themes.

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
  await page.setViewportSize({ width: 1280, height: 1800 });
  await page.goto(`${server.url}/?session-preview=mcp-renderers&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  const group = page.locator('[data-part="work-group"]').first();
  await group.getByRole("button", { name: /Worked for/ }).click();
  // A failed row opens by itself; open the others, never toggle one shut.
  for (const row of await group.locator('[data-part="tool-row"]').all()) {
    const toggle = row.getByRole("button").first();
    if ((await toggle.getAttribute("aria-expanded")) === "false") await toggle.click();
  }
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-203 ${mode}: DataTable (NULLs + truncation), JsonTree, and McpError renderers`, async ({ page, context }) => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, mode);

    // 1. Database MCP DataTable: postgres.query, 100 of 105 rows, truncation banner, NULLs, Copy CSV, Table | Raw toggle.
    await expect(page.getByText("postgres.query").first()).toBeVisible();
    await expect(page.getByText("100 of 105 rows", { exact: true })).toBeVisible();
    await expect(page.getByText("Showing first 100 of 105 rows.")).toBeVisible();
    await expect(page.getByText("alice@acme.dev")).toBeVisible();
    await expect(page.getByText("NULL").first()).toBeVisible();

    await page.getByRole("button", { name: "Copy CSV" }).click();
    await expect(page.getByRole("button", { name: "Copied CSV" })).toBeVisible();
    const csv = await page.evaluate(() =>
      (globalThis as unknown as { navigator: { clipboard: { readText(): Promise<string> } } }).navigator.clipboard.readText(),
    );
    expect(csv).toContain("id,email,role,active,credits");
    expect(csv).toContain("1,alice@acme.dev,,true,1200");

    // 2. Structured JSON MCP response: linear.get_issue, JsonTree nodes, Structured | Raw toggle.
    await expect(page.getByText("linear.get_issue")).toBeVisible();
    const structuredPanel = page.getByRole("tabpanel", { name: "Structured" });
    await expect(structuredPanel.getByText('"FUG-203"')).toBeVisible();
    await expect(structuredPanel.getByText('"MCP Tool Result Renderers & Structured Viewers"')).toBeVisible();

    // 3. Structured MCP error card: role="alert", QUERY_TIMEOUT badge, message, expandable details.
    const alert = page.getByRole("alert");
    await expect(alert).toBeVisible();
    await expect(alert.getByText("QUERY_TIMEOUT")).toBeVisible();
    await expect(alert.getByText("Statement cancelled due to statement timeout after 5000ms.")).toBeVisible();
    await alert.getByRole("button", { name: "Show structured details" }).click();
    await expect(alert.getByText("analytics_prod")).toBeVisible();

    await page.waitForTimeout(450);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug203-mcp-renderers-${mode}.png`) });
    expect(errors).toEqual([]);
  });
}

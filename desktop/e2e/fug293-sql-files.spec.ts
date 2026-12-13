import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-293 (D1f): a .sql file in the File slot with its connection bar, Run, the results panel, the prod warning, the transaction, completion and
// the history, under the strict CSP, against the preview host in src/renderer/preview/sqlFileScenario.ts. Each scene is shot in light and dark.

test.describe.configure({ timeout: 90_000 });

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

interface Preview {
  runs: { sql: string; acknowledged: boolean; session: string }[];
  opened: string[];
  closed: string[];
  commits: number;
  rollbacks: number;
  cancels: number;
  historySearches: string[];
  busy: boolean;
}
const preview = <T>(page: Page, read: (p: Preview) => T): Promise<T> => page.evaluate(`(${read.toString()})(globalThis.__sqlPreview)`) as Promise<T>;

const watch = (page: Page): string[] => {
  const problems: string[] = [];
  page.on("pageerror", (err) => problems.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") problems.push(`console.error: ${msg.text()}`);
  });
  return problems;
};

async function shot(page: Page, name: string) {
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

/** The session preview with the File slot already on the .sql file, on a connection. */
async function open(page: Page, mode: "light" | "dark", conn = "db-orders"): Promise<Locator> {
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto(`${server.url}/?session-preview=sql-file&theme=${mode}&conn=${conn}`, { waitUntil: "networkidle" });
  const slot = page.locator('[data-testid="slot-file"]');
  await expect(slot.locator('[data-part="sql-frame"]')).toBeVisible();
  await expect(slot.locator(".cm-content")).toBeVisible();
  await expect(slot.locator('[data-part="sql-bar"]')).toBeVisible();
  return slot;
}

const content = (slot: Locator) => slot.locator(".cm-content");
const results = (slot: Locator) => slot.locator('[data-part="sql-results"]');

/** Puts the caret on a 1-based line of the buffer. */
async function goToLine(page: Page, slot: Locator, line: number) {
  await content(slot).click();
  await page.keyboard.press("Control+Home");
  for (let i = 1; i < line; i++) await page.keyboard.press("ArrowDown");
}

const run = (page: Page) => page.keyboard.press("Control+Enter");

for (const mode of ["light", "dark"] as const) {
  const name = (scene: string) => `sql-file-${scene}-${mode}`;

  test(`FUG-293 ${mode}: a .sql file has the connection bar, Run on the statement at the cursor, and the statement is marked`, async ({ page }) => {
    const problems = watch(page);
    const slot = await open(page, mode);
    const bar = slot.locator('[data-part="sql-bar"]');
    // The connection is the file's own choice; its label and color are in the bar.
    await expect(bar.getByRole("combobox", { name: "Connection" })).toContainText("Orders (RDS)");
    await expect(bar.locator('[data-part="db-env"]')).toHaveAttribute("data-env", "prod");
    await expect(bar.locator('[data-part="sql-database"]')).toContainText("orders");
    await expect(bar.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
    await expect(bar.getByRole("button", { name: "Run All" })).toBeEnabled();
    await expect(bar.getByRole("button", { name: "History" })).toBeVisible();
    await expect(bar.getByText("Transaction open")).toHaveCount(0);
    // The statement at the caret is the one drawn as running; moving the caret moves the mark.
    await goToLine(page, slot, 2);
    await expect(slot.locator(".cm-sql-statement")).toHaveCount(2);
    await goToLine(page, slot, 6);
    await expect(slot.locator(".cm-sql-statement")).toHaveCount(1);
    await expect(slot.locator(".cm-sql-statement")).toContainText("UPDATE orders");
    // No session until the first run, and nothing runs on its own.
    expect(await preview(page, (p) => p.opened.length + p.runs.length)).toBe(0);
    await goToLine(page, slot, 2);
    await shot(page, name("bar"));
    expect(problems).toEqual([]);
  });

  test(`FUG-293 ${mode}: two result tabs, one pinned; a new run replaces only the one that is not`, async ({ page }) => {
    const problems = watch(page);
    const slot = await open(page, mode);
    await goToLine(page, slot, 2);
    await run(page);
    await expect(results(slot).locator('[role="grid"]')).toBeVisible();
    await expect(results(slot).locator('[data-part="result-tab"]')).toHaveCount(1);
    await expect(results(slot).locator('[data-part="loaded-count"]')).toHaveText("40 rows");
    // Pin the first result, then run the next statement.
    await slot.getByRole("button", { name: "Pin result" }).click();
    await expect(results(slot).locator('[data-part="pin-icon"]')).toHaveCount(1);
    await goToLine(page, slot, 4);
    await run(page);
    await expect(results(slot).locator('[data-part="result-tab"]')).toHaveCount(2);
    await expect(results(slot).locator('[data-part="loaded-count"]')).toHaveText("20 rows");
    await expect(results(slot).locator('[data-part="pin-icon"]')).toHaveCount(1);
    // The session is the file's one, and the host got exactly the statements at the caret, never the whole file.
    expect(await preview(page, (p) => p.opened.length)).toBe(1);
    const runs = await preview(page, (p) => p.runs.map((r) => r.sql));
    expect(runs).toHaveLength(2);
    expect(runs[0]).toContain("FROM orders");
    expect(runs[0]).not.toContain("customers");
    expect(runs[1]).toBe("SELECT id, name, email FROM customers ORDER BY name");
    await shot(page, name("results"));
    // A third run replaces the tab that is not pinned and keeps the pinned one.
    await run(page);
    await expect(results(slot).locator('[data-part="result-tab"]')).toHaveCount(2);
    await expect(results(slot).locator('[data-part="pin-icon"]')).toHaveCount(1);
    expect(problems).toEqual([]);
  });

  test(`FUG-293 ${mode}: a failed statement shows the server's message as text and the editor jumps to where it failed`, async ({ page }) => {
    const problems = watch(page);
    const slot = await open(page, mode);
    await goToLine(page, slot, 8);
    await run(page);
    const error = results(slot).locator('[data-part="statement-error"]');
    await expect(error).toContainText("The server refused the statement");
    await expect(error).toContainText("42P01");
    // Control and bidi characters of the server's text are made visible, and nothing is a link.
    await expect(error).toContainText("<U+202E>");
    await expect(error).toContainText("<U+0007>");
    await expect(results(slot).locator("a")).toHaveCount(0);
    // The jump: the failing name is marked, and the caret is there.
    await expect(slot.locator(".cm-sql-error")).toHaveCount(1);
    await expect(slot.locator(".cm-sql-error")).toHaveText("m");
    await expect(results(slot).getByRole("button", { name: "Go to the error" })).toBeVisible();
    await shot(page, name("error"));
    // Typing clears the mark.
    await page.keyboard.type("x");
    await expect(slot.locator(".cm-sql-error")).toHaveCount(0);
    expect(problems).toEqual([]);
  });

  test(`FUG-293 ${mode}: BEGIN shows Transaction open with Commit and Rollback, kept across runs; Commit ends it`, async ({ page }) => {
    const problems = watch(page);
    const slot = await open(page, mode, "db-local");
    await content(slot).click();
    await page.keyboard.press("Control+End");
    await page.keyboard.type("\n\nBEGIN;");
    await run(page);
    const bar = slot.locator('[data-part="sql-bar"]');
    await expect(bar.getByText("Transaction open")).toBeVisible();
    await expect(bar).toHaveAttribute("data-tx", "open");
    await expect(bar.getByRole("button", { name: "Commit" })).toBeEnabled();
    await expect(bar.getByRole("button", { name: "Rollback" })).toBeEnabled();
    // Another run on the same session leaves it open, and the connection cannot be changed under it.
    await goToLine(page, slot, 2);
    await run(page);
    await expect(results(slot).locator('[role="grid"]')).toBeVisible();
    await expect(bar.getByText("Transaction open")).toBeVisible();
    await expect(bar.getByRole("combobox", { name: "Connection" })).toBeDisabled();
    expect(await preview(page, (p) => new Set(p.runs.map((r) => r.session)).size)).toBe(1);
    await shot(page, name("transaction"));
    await bar.getByRole("button", { name: "Commit" }).click();
    await expect(bar.getByText("Transaction open")).toHaveCount(0);
    expect(await preview(page, (p) => p.commits)).toBe(1);
    expect(problems).toEqual([]);
  });

  test(`FUG-293 ${mode}: a write on prod asks first, shows the statement and why, and only Run anyway sends the acknowledgment`, async ({ page }) => {
    const problems = watch(page);
    const slot = await open(page, mode);
    await goToLine(page, slot, 6);
    await run(page);
    const dialog = page.locator('[data-part="run-warning"]');
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText("Orders (RDS)");
    await expect(dialog.locator('[data-part="db-env"], [data-part="server-text"]').first()).toBeVisible();
    await expect(dialog.locator('[data-part="warning-sql"]')).toHaveText("UPDATE orders SET status = 'paid' WHERE id = 7");
    await expect(dialog.locator('[data-reason="write"]')).toBeVisible();
    // The host was asked once, without the acknowledgment, and nothing ran.
    expect(await preview(page, (p) => p.runs.map((r) => r.acknowledged))).toEqual([false]);
    await expect(results(slot).locator('[data-part="result-tab"]')).toHaveCount(0);
    await shot(page, name("warning"));
    // Cancel sends nothing.
    await page.locator('[data-part="warning-cancel"]').click();
    await expect(dialog).toHaveCount(0);
    expect(await preview(page, (p) => p.runs.length)).toBe(1);
    // Run again and confirm: the same statement is sent again with the acknowledgment, for that send only.
    await goToLine(page, slot, 6);
    await run(page);
    await page.locator('[data-part="warning-run-anyway"]').click();
    await expect(results(slot).locator('[data-part="result-tab"]')).toHaveCount(1);
    await expect(results(slot).locator('[data-part="result-message"]')).toContainText("1 row affected.");
    expect(await preview(page, (p) => p.runs.map((r) => r.acknowledged))).toEqual([false, false, true]);
    // The next run asks again: the acknowledgment was never kept.
    await goToLine(page, slot, 6);
    await run(page);
    await expect(page.locator('[data-part="run-warning"]')).toBeVisible();
    expect(await preview(page, (p) => p.runs.map((r) => r.acknowledged))).toEqual([false, false, true, false]);
    expect(problems).toEqual([]);
  });

  test(`FUG-293 ${mode}: completion offers the tables and columns of the connection and the dialect's keywords`, async ({ page }) => {
    const problems = watch(page);
    const slot = await open(page, mode);
    await content(slot).click();
    await page.keyboard.press("Control+End");
    await page.keyboard.type("\n\nSELECT * FROM ord");
    const popup = slot.locator(".cm-tooltip-autocomplete");
    await expect(popup).toBeVisible();
    await expect(popup).toContainText("orders");
    await expect(popup).toContainText("order_items");
    await shot(page, name("completion"));
    await page.keyboard.press("Escape");
    // A column of the table, after its name and a dot, and a keyword.
    await page.keyboard.type("ers WHERE orders.");
    await expect(slot.locator(".cm-tooltip-autocomplete")).toContainText("total");
    await page.keyboard.press("Escape");
    expect(problems).toEqual([]);
  });

  test(`FUG-293 ${mode}: the history searches the SQL, marks the agent's runs, and Re-run only puts the statement in the editor`, async ({ page }) => {
    const problems = watch(page);
    const slot = await open(page, mode);
    await slot.locator('[data-part="sql-bar"]').getByRole("button", { name: "History" }).click();
    const history = slot.locator('[data-part="sql-history"]');
    await expect(history.locator('[data-part="history-row"]')).toHaveCount(4);
    await expect(history.locator('[data-part="history-agent"]')).toHaveCount(1);
    await expect(history.locator('[data-part="history-row"][data-source="agent"]')).toContainText("UPDATE orders");
    await expect(history.getByText("Failed")).toBeVisible();
    await shot(page, name("history"));
    await history.getByPlaceholder("Search the SQL").fill("customers");
    await expect(history.locator('[data-part="history-row"]')).toHaveCount(1);
    await expect(history.locator('[data-part="history-sql"]')).toContainText("FROM customers");
    expect(await preview(page, (p) => p.historySearches.at(-1))).toBe("customers");
    // Re-run puts the statement at the end of the file and runs nothing.
    const before = await preview(page, (p) => p.runs.length);
    await history.getByRole("button", { name: "Re-run" }).click();
    await expect(content(slot)).toContainText("WHERE email LIKE '%@example.test'");
    expect(await preview(page, (p) => p.runs.length)).toBe(before);
    expect(problems).toEqual([]);
  });
}

test("FUG-293: a busy host turns Run off with a tooltip, not an error, and Run comes back", async ({ page }) => {
  const problems = watch(page);
  const slot = await open(page, "light", "db-local");
  await goToLine(page, slot, 2);
  await page.evaluate("globalThis.__sqlPreview.busy = true");
  await run(page);
  const bar = slot.locator('[data-part="sql-bar"]');
  await expect(bar.locator('[data-part="run-wrap"]')).toHaveAttribute("data-blocked", "true");
  await expect(bar.getByRole("button", { name: "Run", exact: true })).toBeDisabled();
  await expect(page.locator('[role="alert"]')).toHaveCount(0);
  await bar.locator('[data-part="run-wrap"]').hover();
  await expect(page.getByText(/still running on this connection/)).toBeVisible();
  await page.evaluate("globalThis.__sqlPreview.busy = false");
  await expect(bar.locator('[data-part="run-wrap"]')).not.toHaveAttribute("data-blocked", "true", { timeout: 10_000 });
  await run(page);
  await expect(results(slot).locator('[role="grid"]')).toBeVisible();
  expect(problems).toEqual([]);
});

test("FUG-293: the statement in the warning shows hidden characters, so SQL someone else wrote cannot hide what it does", async ({ page }) => {
  const problems = watch(page);
  const slot = await open(page, "light");
  await content(slot).click();
  await page.keyboard.press("Control+End");
  await page.keyboard.insertText("\n\nDELETE FROM orders -- ‮drop​");
  await run(page);
  const sql = page.locator('[data-part="warning-sql"]');
  await expect(sql).toContainText("<U+202E>");
  await expect(sql).toContainText("<U+200B>");
  await expect(page.locator('[data-part="warning-hidden"]')).toBeVisible();
  await expect(page.locator('[data-reason="no_where"]')).toBeVisible();
  expect(await preview(page, (p) => p.runs.every((r) => !r.acknowledged))).toBe(true);
  expect(problems).toEqual([]);
});

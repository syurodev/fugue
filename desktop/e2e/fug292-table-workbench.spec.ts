import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-292 (D1e): the table workbench and the shared result grid under the strict CSP, against the preview host in
// src/renderer/preview/databaseQueryPreview.ts. Each scene is shot in light and dark.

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

type Recorded = {
  opened: string[];
  closed: string[];
  browses: { table: string; filter: string; sortIndex: number | null; sortDesc: boolean; fk: string; fkValues: string[] }[];
  pages: { queryId: string; rows: number }[];
  cells: { row: number; column: number }[];
  counts: { table: string; filter: string }[];
  canceledCounts: number;
};
const recorded = (page: Page) => page.evaluate(() => (globalThis as unknown as { __databaseQueryRecorded: Recorded }).__databaseQueryRecorded);

function watchConsole(page: Page): string[] {
  const lines: string[] = [];
  page.on("pageerror", (err) => lines.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => lines.push(`console.${msg.type()}: ${msg.text()}`));
  return lines;
}

async function shot(page: Page, name: string) {
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

const byKey = (page: Page, key: string) => page.locator(`[data-row-key="${key}"]`);
const row = (page: Page, text: string) => page.locator('[data-part="db-row"]', { hasText: text }).first();
const grid = (page: Page) => page.locator('[role="grid"][data-part="grid-scroll"]:visible');
const cell = (page: Page, r: number, c: number) => grid(page).locator(`[data-r="${r}"] [data-c="${c}"]`);

/** Opens the preview, walks the tree to `public` > Tables and opens `table` in the workbench. */
async function openTable(page: Page, theme: "light" | "dark", table: string) {
  await page.goto(`${server.url}/?database-preview=1&scene=list&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.locator('[data-testid="app-sidebar"]')).toBeVisible();
  await row(page, "Orders (RDS)").click();
  await page.locator('[data-part="db-row"][data-kind="database"]').click();
  await byKey(page, "s:db-orders:orders:public").click();
  await byKey(page, "f:s:db-orders:orders:public:table").click();
  await page
    .locator(`[data-part="db-row"][data-kind="object"]`, { hasText: new RegExp(`^${table}$`) })
    .first()
    .click();
  await expect(page.locator('[data-part="workbench"]:visible')).toBeVisible();
  await expect(grid(page)).toBeVisible();
}

for (const theme of ["light", "dark"] as const) {
  const name = (scene: string) => `table-workbench-${scene}-${theme}`;

  test(`golden screenshots (${theme}): the Data tab with mixed types, the JSON viewer, a cut value, Columns, DDL, an FK jump`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const logs = watchConsole(page);
    try {
      await openTable(page, theme, "orders");
      // The header names the connection, its label and the table.
      await expect(page.locator('[data-part="workbench-header"]')).toContainText("Orders (RDS)");
      await expect(page.locator('[data-part="workbench-header"] [data-part="db-env"]')).toHaveText("prod");
      // Nothing about the rows came from anything but the host's own session: one open session, one browse.
      expect((await recorded(page)).opened).toHaveLength(1);
      expect((await recorded(page)).browses).toEqual([{ table: "orders", filter: "", sortIndex: null, sortDesc: false, fk: "", fkValues: [] }]);

      // Mixed types: NULL is told apart from an empty string, a cut value has its marker, binary shows hex and length.
      await expect(page.locator('[data-part="loaded-count"]')).toHaveText("120 rows loaded");
      await expect(cell(page, 0, 6)).toHaveText("Customer note 1");
      await expect(cell(page, 4, 6)).toHaveAttribute("data-tone", "null");
      await expect(cell(page, 4, 6)).toHaveText("NULL");
      await expect(cell(page, 6, 6)).toHaveAttribute("data-tone", "empty");
      await expect(cell(page, 6, 6)).toHaveText("empty");
      await expect(cell(page, 3, 6).locator('[data-part="cut-marker"]')).toBeVisible();
      // The columns past the right edge are not drawn until the grid scrolls to them.
      await expect(cell(page, 0, 8)).toHaveCount(0);
      await grid(page).evaluate((el) => {
        el.scrollLeft = el.scrollWidth;
      });
      await expect(cell(page, 0, 8)).toContainText("0xDEADBEEF");
      await expect(cell(page, 0, 8)).toContainText("2048 B");
      // A control and bidi character is visible, and the cell is one line.
      await expect(cell(page, 2, 6)).toHaveText("evil<U+202E>text<U+000A>next line");
      await expect(cell(page, 2, 6)).toHaveAttribute("data-flagged", "true");
      // Estimate and the exact count on request.
      await expect(page.locator('[data-part="row-estimate"]')).toHaveText("≈ 120 rows");
      await grid(page).evaluate((el) => {
        el.scrollLeft = 0;
      });
      await expect(page.locator('[data-part="grid-scroll"]:visible [data-part="fk-arrow"]').first()).toBeVisible();
      await cell(page, 0, 0).click();
      await shot(page, name("data"));

      // JSON: pretty-printed in the viewer, with the 20-digit number kept exactly.
      await grid(page).evaluate((el) => {
        el.scrollLeft = el.scrollWidth;
      });
      await cell(page, 0, 7).dblclick();
      const viewer = page.locator('[data-part="cell-viewer"]');
      await expect(viewer).toBeVisible();
      await expect(viewer.locator('[data-part="cell-value"]')).toContainText('"big": 12345678901234567890');
      await expect(viewer.locator('[data-part="cell-value"]')).toContainText('"tags": [\n    "gift"');
      expect((await recorded(page)).cells).toEqual([]);
      await shot(page, name("json-viewer"));
      await page.keyboard.press("Escape");
      await expect(viewer).toBeHidden();

      // A cut value is read whole with FetchCell when the viewer opens.
      await cell(page, 3, 6).dblclick();
      await expect(viewer.locator('[data-part="cell-value"]')).toContainText("The quick brown fox", { timeout: 10_000 });
      await expect(viewer).toContainText("120,000 bytes");
      expect((await recorded(page)).cells).toEqual([{ row: 3, column: 6 }]);
      await page.keyboard.press("Escape");

      await page.getByRole("tab", { name: "Columns" }).click();
      await expect(page.locator('[data-part="columns-table"] tbody tr')).toHaveCount(9);
      await expect(page.locator('[data-part="columns-table"]')).toContainText("Order total in the shop currency");
      await shot(page, name("columns"));

      await page.getByRole("tab", { name: "DDL" }).click();
      await expect(page.locator('[data-part="ddl-view"] .cm-content')).toContainText("CREATE TABLE public.orders", { timeout: 15_000 });
      await shot(page, name("ddl"));

      await page.getByRole("tab", { name: "Foreign keys" }).click();
      await expect(page.locator('[data-part="fk-table"]')).toContainText("orders_customer_fk");
      await expect(page.locator('[data-part="fk-table"]')).toContainText("order_items_order_fk");

      // A foreign key cell has an arrow that opens the referenced row in a new tab, filtered by the key.
      await page.getByRole("tab", { name: "Data" }).click();
      await grid(page).evaluate((el) => {
        el.scrollLeft = 0;
      });
      await cell(page, 0, 1).locator('[data-part="fk-arrow"]').click();
      await expect(page.locator('[data-part="table-tab"]')).toHaveText(["orders", "customerskey"]);
      await expect(page.locator('[data-part="workbench"][data-table="customers"] [data-part="loaded-count"]')).toHaveText("1 row loaded");
      const jump = (await recorded(page)).browses.at(-1);
      expect(jump).toMatchObject({ table: "customers", fk: "orders_customer_fk", fkValues: ["2"], filter: '"id" = 2' });
      // The filter the host built is in the bar, as text the user can edit.
      await expect(page.locator('[data-part="workbench"][data-table="customers"] .cm-content')).toContainText('"id" = 2');
      await expect(cell(page, 0, 1)).toHaveText("Customer 2");
      await shot(page, name("fk-jump"));
      // A NULL key has no arrow.
      await page.locator('[data-part="table-tab"]', { hasText: "orders" }).first().click();
      await expect(page.locator('[data-part="workbench"][data-table="customers"]')).toBeHidden();
      await grid(page).evaluate((el) => {
        el.scrollLeft = 0;
      });
      await expect(cell(page, 16, 1)).toHaveAttribute("data-tone", "null");
      await expect(cell(page, 16, 1).locator('[data-part="fk-arrow"]')).toHaveCount(0);
    } finally {
      await context.close();
    }
    expect(logs.filter((l) => l.startsWith("pageerror") || l.startsWith("console.error"))).toEqual([]);
  });
}

test("filter, sort, count, cancel and the single-statement refusal", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
  const page = await context.newPage();
  const logs = watchConsole(page);
  try {
    await openTable(page, "light", "orders");
    const bar = page.locator('[data-part="workbench"]:visible [data-part="filter-bar"]');
    const typeFilter = async (text: string) => {
      await bar.locator(".cm-content").click();
      await page.keyboard.press("ControlOrMeta+a");
      if (text === "") await page.keyboard.press("Backspace");
      else await page.keyboard.type(text);
    };
    // Column completion from the table's columns.
    await bar.locator(".cm-content").click();
    await page.keyboard.type("cust");
    await expect(page.locator(".cm-tooltip-autocomplete")).toContainText("customer_id");
    await page.keyboard.press("Escape");

    await typeFilter("total > 1000");
    await page.keyboard.press("Enter");
    await expect(page.locator('[data-part="loaded-count"]')).toHaveText("40 rows loaded");
    expect((await recorded(page)).browses.at(-1)).toMatchObject({ filter: "total > 1000" });

    // A second statement is refused by the host and nothing changes.
    await typeFilter("total > 1; DROP TABLE orders");
    await page.keyboard.press("Enter");
    await expect(page.getByText("The filter must be one condition")).toBeVisible();
    expect((await recorded(page)).browses.at(-1)).toMatchObject({ filter: "total > 1000" });
    await expect(page.locator('[data-part="loaded-count"]')).toHaveText("40 rows loaded");

    // Sorting re-runs the browse with the column's index and a direction; a third click clears it.
    await typeFilter("");
    await page.keyboard.press("Enter");
    await expect(page.locator('[data-part="loaded-count"]')).toHaveText("120 rows loaded");
    const head = (n: string) => grid(page).getByRole("columnheader", { name: new RegExp(`^${n}`) });
    await head("total").click();
    await expect(head("total")).toHaveAttribute("aria-sort", "ascending");
    expect((await recorded(page)).browses.at(-1)).toMatchObject({ sortIndex: 3, sortDesc: false, filter: "" });
    await head("total").click();
    await expect(head("total")).toHaveAttribute("aria-sort", "descending");
    await expect(cell(page, 0, 0)).toHaveText("120");
    expect((await recorded(page)).browses.at(-1)).toMatchObject({ sortIndex: 3, sortDesc: true });
    await head("total").click();
    expect((await recorded(page)).browses.at(-1)).toMatchObject({ sortIndex: null, sortDesc: false });

    // The exact count is explicit, and can be canceled.
    await page.getByRole("button", { name: "Count rows" }).click();
    await expect(page.locator('[data-part="row-count"][data-exact="true"]')).toHaveText("120 rows");
    await typeFilter("slow = 1");
    await page.keyboard.press("Enter");
    await page.getByRole("button", { name: "Count rows" }).click();
    await expect(page.getByRole("button", { name: "Cancel count" })).toBeVisible();
    await page.getByRole("button", { name: "Cancel count" }).click();
    await expect.poll(async () => (await recorded(page)).canceledCounts).toBe(1);
    await expect(page.getByRole("button", { name: "Count rows" })).toBeVisible();

    // The export sheet opens from the grid, for the table under the filter that ran.
    await typeFilter("total > 1000");
    await page.keyboard.press("Enter");
    await expect(page.locator('[data-part="loaded-count"]')).toHaveText("40 rows loaded");
    await page.getByRole("button", { name: "Export…" }).click();
    await expect(page.locator('[data-part="export-sheet"]').getByRole("heading", { name: "Export orders" })).toBeVisible();
  } finally {
    await context.close();
  }
  expect(logs.filter((l) => l.startsWith("pageerror") || l.startsWith("console.error"))).toEqual([]);
});

test("selection and every copy format on the clipboard", async ({ browser }) => {
  const context = await browser.newContext({
    viewport: { width: 1440, height: 900 },
    deviceScaleFactor: 1,
    permissions: ["clipboard-read", "clipboard-write"],
  });
  const page = await context.newPage();
  try {
    await openTable(page, "light", "customers");
    const clip = () =>
      page.evaluate(() => (globalThis as unknown as { navigator: { clipboard: { readText(): Promise<string> } } }).navigator.clipboard.readText());
    await cell(page, 0, 1).click();
    await page.keyboard.press("ControlOrMeta+c");
    await expect.poll(clip).toBe("Customer 1");
    // A range, copied as CSV through the menu.
    await cell(page, 1, 2).click({ modifiers: ["Shift"] });
    await cell(page, 1, 2).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Copy as CSV" }).click();
    await expect.poll(clip).toBe("name,email\nCustomer 1,customer1@example.test\nCustomer 2,customer2@example.test\n");
    // Every format is offered, and there is no HTML.
    await cell(page, 0, 0).click({ button: "right" });
    await expect(page.getByRole("menuitem", { name: /^Copy as/ })).toHaveText([
      "Copy as TSV",
      "Copy as CSV",
      "Copy as JSON",
      "Copy as Markdown",
      "Copy as SQL INSERT",
    ]);
    await page.getByRole("menuitem", { name: "Copy as SQL INSERT" }).click();
    await expect.poll(clip).toBe('INSERT INTO "public"."customers" ("id") VALUES (1);\n');
    // A row and a column.
    await grid(page).locator('[data-rownum="2"]').click();
    await page.keyboard.press("ControlOrMeta+c");
    await expect.poll(clip).toBe("id\tname\temail\n3\tCustomer 3\tcustomer3@example.test\n");
    await page.getByRole("columnheader", { name: /^id/ }).click({ modifiers: ["ControlOrMeta"] });
    await page.keyboard.press("ControlOrMeta+c");
    await expect.poll(async () => (await clip()).split("\n").length).toBe(22);
  } finally {
    await context.close();
  }
});

for (const theme of ["light", "dark"] as const) {
  test(`golden screenshot (${theme}): the 50,000-row stop`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    try {
      await openTable(page, theme, "order_items");
      await expect(page.locator('[data-part="loaded-count"]')).toHaveText("500 rows loaded");
      // Scrolling to the end loads the next page, again and again, until the cap.
      const scroller: Locator = grid(page);
      await expect
        .poll(
          async () => {
            await scroller.evaluate((el) => {
              el.scrollTop = el.scrollHeight;
            });
            return page.locator('[data-part="row-cap"]').count();
          },
          { timeout: 60_000, intervals: [100] },
        )
        .toBe(1);
      await expect(page.locator('[data-part="loaded-count"]')).toHaveText("50,000 rows loaded");
      await expect(page.locator('[data-part="row-cap"]')).toContainText("Stopped at 50,000 rows");
      const pages = (await recorded(page)).pages;
      expect(pages.reduce((n, p) => n + p.rows, 500)).toBe(50_001);
      // No further page is asked for once the cap is reached.
      const before = (await recorded(page)).pages.length;
      await scroller.evaluate((el) => {
        el.scrollTop = el.scrollHeight;
      });
      await page.waitForTimeout(300);
      expect((await recorded(page)).pages.length).toBe(before);
      await shot(page, name50(theme));
    } finally {
      await context.close();
    }
  });
}
const name50 = (theme: string) => `table-workbench-row-cap-${theme}`;

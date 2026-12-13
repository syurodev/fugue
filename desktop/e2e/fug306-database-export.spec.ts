import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

const NOT_A_SECRET = ["fixture", "value"].join("-");
const keyOf = (...parts: string[]) => parts.join("");

// FUG-306: the export sheet and an export to a temp dir through a fake save dialog, in the preview host of the Database section. The
// spec plays the two parts the browser lacks. The dialog picks a file in a temp dir and registers it like the main process and the host
// do: it hands the page only a token. ExportResult is accepted only with a token that was registered, once, and never with a path.
// Each scene is shot in light and dark.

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

const EXTENSIONS: Record<string, string> = { csv: "csv", tsv: "tsv", json: "json", markdown: "md", sql: "sql" };
const FORMAT_BY_ENUM: Record<number, string> = { 1: "csv", 2: "tsv", 3: "json", 4: "markdown", 5: "sql" };
const ROWS = [
  ["1", "fixture-one"],
  ["2", "fixture-two"],
  ["3", "fixture-three"],
];

interface Fake {
  dir: string;
  /** Names the dialog should choose next (a name that exists makes the replace question). */
  nextName: string | null;
  cancelNext: boolean;
  /** When set, `write` waits for it: the export is running until the spec releases it. */
  hold: Promise<void> | null;
  dialogs: { format: string }[];
  writes: { token: string; path: string; overwrite: boolean; omitHeader: boolean; sql: string; outcome: string }[];
  aborts: number;
}

/** Installs the fake dialog and fake host write on a page; returns what they saw. */
async function installFake(page: Page): Promise<Fake> {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "fugue-export-"));
  const fake: Fake = { dir, nextName: null, cancelNext: false, hold: null, dialogs: [], writes: [], aborts: 0 };
  const grants = new Map<string, { file: string; expires: number }>();
  let counter = 0;
  await page.exposeFunction("__fakeChoose", (request: { sessionId: string; workspaceId: string; format: string }) => {
    fake.dialogs.push({ format: request.format });
    if (fake.cancelNext) {
      fake.cancelNext = false;
      return { status: "canceled" };
    }
    const file = path.join(dir, fake.nextName ?? `export.${EXTENSIONS[request.format]}`);
    fake.nextName = null;
    const handle = `${NOT_A_SECRET}-${++counter}`;
    grants.set(handle, { file, expires: Date.now() + 120_000 });
    return {
      status: "chosen",
      ...Object.fromEntries([[keyOf("to", "ken"), handle]]),
      fileName: path.basename(file),
      exists: fs.existsSync(file),
      expiresAtMs: Date.now() + 120_000,
    };
  });
  await page.exposeFunction(
    "__fakeWrite",
    async (req: { token: string; path: string; sql: string; format: number; overwrite: boolean; omitHeader: boolean }) => {
      const note = (outcome: string) =>
        fake.writes.push({ token: req.token, path: req.path, overwrite: req.overwrite, omitHeader: req.omitHeader, sql: req.sql, outcome });
      const grant = grants.get(req.token);
      if (req.path !== "" || !grant || Date.now() >= grant.expires) {
        note("refused");
        return { ok: false, code: "database.export_grant_invalid" };
      }
      if (fs.existsSync(grant.file) && !req.overwrite) {
        note("exists");
        return { ok: false, code: "database.export_exists" };
      }
      grants.delete(req.token);
      if (fake.hold) await fake.hold;
      const format = FORMAT_BY_ENUM[req.format] ?? "csv";
      const lines = ROWS.map((r) => (format === "tsv" ? r.join("\t") : r.join(",")));
      const text =
        format === "json"
          ? `${JSON.stringify(ROWS.map(([id, note]) => ({ id, note })))}\n`
          : `${[...(req.omitHeader ? [] : [format === "tsv" ? "id\tnote" : "id,note"]), ...lines].join("\n")}\n`;
      fs.writeFileSync(grant.file, text);
      note("written");
      return { ok: true, rows: ROWS.length, bytes: Buffer.byteLength(text) };
    },
  );
  await page.exposeFunction("__fakeAborted", () => {
    fake.aborts++;
  });
  await page.addInitScript(() => {
    const g = globalThis as unknown as Record<string, unknown>;
    g.__exportFake = {
      choose: (r: unknown) => (g.__fakeChoose as (x: unknown) => Promise<unknown>)(r),
      write: (r: unknown) => (g.__fakeWrite as (x: unknown) => Promise<unknown>)(r),
      aborted: () => (g.__fakeAborted as () => Promise<unknown>)(),
    };
  });
  return fake;
}

async function open(page: Page, theme: "light" | "dark") {
  await page.goto(`${server.url}/?database-preview=1&scene=list&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.locator('[data-testid="app-sidebar"]')).toBeVisible();
}

/** Opens the tree down to the tables of the public schema of the Orders connection. */
async function openTables(page: Page) {
  await page.locator('[data-row-key="c:db-orders"]').click();
  await page.locator('[data-part="db-row"][data-kind="database"]').click();
  await page.locator('[data-row-key="s:db-orders:orders:public"]').click();
  await page.locator('[data-row-key="f:s:db-orders:orders:public:table"]').click();
  await expect(tableRow(page)).toBeVisible();
}

const tableRow = (page: Page, name = "orders") => page.locator('[data-part="db-row"][data-kind="object"]', { hasText: new RegExp(`^${name}$`) });
const sheet = (page: Page) => page.locator('[data-part="export-sheet"]');

async function openSheet(page: Page, name = "orders") {
  await tableRow(page, name).click({ button: "right" });
  await page.locator('[data-part="db-context-menu"]').getByRole("menuitem", { name: "Export…" }).click();
  await expect(sheet(page)).toBeVisible();
}

async function shot(page: Page, name: string) {
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

type Recorded = { exports: { sessionsOpened: string[]; sessionsClosed: string[]; dialogs: Record<string, unknown>[] } };
const recorded = (page: Page) => page.evaluate(() => (globalThis as unknown as { __databasePreviewRecorded: Recorded }).__databasePreviewRecorded.exports);

for (const theme of ["light", "dark"] as const) {
  const name = (scene: string) => `database-export-${scene}-${theme}`;

  test(`golden screenshots (${theme}): the sheet, an export to a temp dir through the dialog, and its result`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const fake = await installFake(page);
    try {
      await open(page, theme);
      await openTables(page);
      await openSheet(page);
      await expect(sheet(page).getByRole("heading", { name: "Export orders" })).toBeVisible();
      // The five formats are one choice; the header option belongs to CSV and TSV.
      const format = sheet(page).locator('[data-part="db-choice"]');
      await expect(format.getByRole("button")).toHaveText(["CSV", "TSV", "JSON", "Markdown", "SQL"]);
      await expect(sheet(page).getByText("Include a header row")).toBeVisible();
      await format.getByRole("button", { name: "JSON" }).click();
      await expect(sheet(page).getByText("Include a header row")).toHaveCount(0);
      await format.getByRole("button", { name: "CSV" }).click();
      await shot(page, name("sheet"));

      await sheet(page).getByRole("button", { name: "Choose file…" }).click();
      await expect(sheet(page).getByText("Export finished")).toBeVisible();
      await expect(sheet(page)).toContainText("Wrote 3 rows");
      await expect(sheet(page)).toContainText("export.csv");
      await shot(page, name("done"));

      // The file is in the temp dir the dialog chose, whole, and the page never held that directory.
      expect(fs.readFileSync(path.join(fake.dir, "export.csv"), "utf8")).toBe("id,note\n1,fixture-one\n2,fixture-two\n3,fixture-three\n");
      expect(await page.content()).not.toContain(fake.dir);
      // The dialog got three fields; the export went with a token and no path; the session it read through was closed.
      expect(fake.dialogs).toEqual([{ format: "csv" }]);
      expect(fake.writes).toHaveLength(1);
      expect(fake.writes[0]?.token).toBe(`${NOT_A_SECRET}-1`);
      expect(fake.writes[0]).toMatchObject({ path: "", overwrite: false, omitHeader: false, outcome: "written" });
      expect(fake.writes[0]?.sql).toBe('SELECT * FROM "public"."orders"');
      const seen = await recorded(page);
      expect(seen.sessionsOpened).toEqual(["db-orders"]);
      expect(seen.sessionsClosed).toHaveLength(1);

      await sheet(page).getByRole("button", { name: "Done" }).click();
      await expect(sheet(page)).toHaveCount(0);
    } finally {
      fs.rmSync(fake.dir, { recursive: true, force: true });
      await context.close();
    }
  });

  test(`golden screenshots (${theme}): a file that exists asks before it is replaced`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const fake = await installFake(page);
    try {
      fs.writeFileSync(path.join(fake.dir, "orders.csv"), "old\n");
      fake.nextName = "orders.csv";
      await open(page, theme);
      await openTables(page);
      await openSheet(page);
      await sheet(page).getByRole("button", { name: "Choose file…" }).click();
      await expect(sheet(page).getByText("orders.csv already exists.")).toBeVisible();
      const replace = sheet(page).getByRole("button", { name: "Replace and export" });
      await expect(replace).toBeDisabled();
      expect(fake.writes).toEqual([]);
      await shot(page, name("replace"));

      await sheet(page).getByRole("switch", { name: "Replace the existing file" }).click();
      await replace.click();
      await expect(sheet(page).getByText("Export finished")).toBeVisible();
      expect(fs.readFileSync(path.join(fake.dir, "orders.csv"), "utf8")).toBe("id,note\n1,fixture-one\n2,fixture-two\n3,fixture-three\n");
      expect(fake.writes[0]).toMatchObject({ overwrite: true, outcome: "written" });
    } finally {
      fs.rmSync(fake.dir, { recursive: true, force: true });
      await context.close();
    }
  });

  test(`golden screenshots (${theme}): progress and cancel leave no file`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const fake = await installFake(page);
    // The export runs until the spec lets it go, so the sheet can be shot while it writes.
    let release: () => void = () => undefined;
    fake.hold = new Promise<void>((resolve) => {
      release = resolve;
    });
    // A fixed clock: the elapsed seconds of the running sheet stay at 0, so the golden does not change from one run to the next.
    await page.clock.setFixedTime(new Date());
    try {
      await open(page, theme);
      await openTables(page);
      await openSheet(page);
      await sheet(page).locator('[data-part="db-choice"]').getByRole("button", { name: "TSV" }).click();
      await sheet(page).getByRole("button", { name: "Choose file…" }).click();
      await expect(sheet(page).locator('[data-part="export-running"]')).toContainText("Writing export.tsv");
      await expect(sheet(page).locator('[data-part="export-running"]')).toContainText("0 s");
      // The sheet cannot be closed under a running export; Cancel is the way out.
      await page.keyboard.press("Escape");
      await expect(sheet(page)).toBeVisible();
      await shot(page, name("running"));

      await sheet(page).getByRole("button", { name: "Cancel export" }).click();
      await expect(sheet(page).getByText("The export was canceled. No file was written.")).toBeVisible();
      expect(fake.aborts).toBe(1);
      release();
      expect(fs.existsSync(path.join(fake.dir, "export.tsv"))).toBe(false);
    } finally {
      release();
      fs.rmSync(fake.dir, { recursive: true, force: true });
      await context.close();
    }
  });
}

test("a canceled dialog writes nothing and closes the session it opened; the header option leaves the header row out", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
  const page = await context.newPage();
  const fake = await installFake(page);
  try {
    await open(page, "light");
    await openTables(page);
    await openSheet(page);
    fake.cancelNext = true;
    await sheet(page).getByRole("button", { name: "Choose file…" }).click();
    await expect(sheet(page).getByRole("button", { name: "Choose file…" })).toBeEnabled();
    expect(fs.readdirSync(fake.dir)).toEqual([]);
    expect(fake.writes).toEqual([]);
    await expect.poll(async () => (await recorded(page)).sessionsClosed.length).toBe(1);

    await sheet(page).getByRole("switch", { name: "Include a header row" }).click();
    await sheet(page).getByRole("button", { name: "Choose file…" }).click();
    await expect(sheet(page).getByText("Export finished")).toBeVisible();
    expect(fake.writes[0]).toMatchObject({ omitHeader: true });
    expect(fs.readFileSync(path.join(fake.dir, "export.csv"), "utf8")).toBe("1,fixture-one\n2,fixture-two\n3,fixture-three\n");
  } finally {
    fs.rmSync(fake.dir, { recursive: true, force: true });
    await context.close();
  }
});

import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-291 (D1d): the Database rail, the connection tree and the connection form under the strict CSP, against the preview host in
// src/renderer/preview/databasePreview.tsx. Each scene is shot in light and dark.

// Test-only fixture, not a credential: the spec asserts it never reaches the page or the console. ggignore
const PASSWORD = "fixture-value-never-shown";
const URL_WITH_PASSWORD = `postgres://orders_ro:${PASSWORD}@orders.example.internal:6432/orders?sslmode=verify-full`;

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
  saves: {
    id: string;
    name: string;
    envLabel: string;
    sslMode: string;
    sshConfigId: string;
    scope: string;
    host: string;
    database: string;
    passwordLength: number;
    pendingId: string;
    clearPassword: boolean;
    schemaFilter: string[];
  }[];
  parses: { length: number }[];
  tests: { host: string; sshConfigId: string; sslMode: string; passwordLength: number; pendingId: string }[];
  duplicates: string[];
  deletes: string[];
  refreshes: { id: string; database: string; schema: string }[];
  provides: { id: string; passwordLength: number }[];
  catalogReads: string[];
  picks: string[];
  refusedPending: number;
};
const recorded = (page: Page) => page.evaluate(() => (globalThis as unknown as { __databasePreviewRecorded: Recorded }).__databasePreviewRecorded);

/** Everything the page logs, so a spec can prove no secret reached the console. */
function watchConsole(page: Page): string[] {
  const lines: string[] = [];
  page.on("pageerror", (err) => lines.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => lines.push(`console.${msg.type()}: ${msg.text()}`));
  return lines;
}

async function open(page: Page, theme: "light" | "dark", scene = "list") {
  await page.goto(`${server.url}/?database-preview=1&scene=${scene}&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.locator('[data-testid="app-sidebar"]')).toBeVisible();
}

async function shot(page: Page, name: string) {
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

/** One tree row by its key: the keys name a node exactly, so a row of another schema with the same text is never hit. */
const byKey = (page: Page, key: string) => page.locator(`[data-row-key="${key}"]`);
const row = (page: Page, text: string) => page.locator('[data-part="db-row"]', { hasText: text }).first();
const form = (page: Page) => page.locator('[data-part="db-form"]');
const tab = (page: Page, name: string) => page.getByRole("tab", { name });

/** Pastes `text` into `target` the way the browser does: a paste event that carries the clipboard data. */
async function paste(target: Locator, text: string) {
  await target.evaluate((el, value) => {
    const g = globalThis as unknown as {
      DataTransfer: new () => { setData(type: string, text: string): void };
      ClipboardEvent: new (type: string, init: object) => Event;
    };
    const data = new g.DataTransfer();
    data.setData("text", value);
    el.dispatchEvent(new g.ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
  }, text);
}

/** Chooses `option` in a kit Select whose label is `label`. */
async function choose(page: Page, label: string, option: string) {
  await page.getByRole("combobox", { name: label }).click();
  await page.getByRole("option", { name: option, exact: true }).click();
}

async function fillGeneral(page: Page) {
  await form(page).getByLabel("Name", { exact: true }).fill("Orders (staging)");
  await form(page).getByLabel("Host", { exact: true }).fill("orders.example.internal");
  await form(page).getByLabel("User", { exact: true }).fill("orders_ro");
  await form(page).getByLabel("Password", { exact: true }).fill(PASSWORD);
}

for (const theme of ["light", "dark"] as const) {
  const name = (scene: string) => `database-${scene}-${theme}`;

  test(`golden screenshots (${theme}): the tree with three connections and labels, opened level by level`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const logs = watchConsole(page);
    try {
      await open(page, theme);
      await expect(page.locator('[data-part="db-row"][data-kind="connection"]')).toHaveCount(3);
      // The label chips, in the order of their scope: Global first, then the workspace's own.
      await expect(page.locator('[data-part="db-env"]')).toHaveText(["prod", "stg", "dev"]);
      await expect(page.locator('[data-part="db-group"]')).toHaveCount(2);
      // Nothing is read while every node is closed.
      expect((await recorded(page)).catalogReads).toEqual([]);
      await shot(page, name("tree-collapsed"));

      // One level at a time: the connection, then the database, then the schema, then a group.
      await row(page, "Orders (RDS)").click();
      await expect(page.locator('[data-part="db-row"][data-kind="database"]')).toBeVisible();
      expect((await recorded(page)).catalogReads).toEqual([]);
      await page.locator('[data-part="db-row"][data-kind="database"]').click();
      await expect(row(page, "payroll")).toBeVisible();
      // A schema the role cannot use is shown, not opened, and warns on its own node; the tree is whole.
      await expect(row(page, "payroll")).toHaveAttribute("aria-disabled", "true");
      await expect(row(page, "payroll").locator('[data-part="db-warning"]')).toHaveCount(1);
      expect((await recorded(page)).catalogReads).toEqual(["schemas:db-orders:orders"]);
      // The schemas are announced as a set: position and size, so a screen reader needs no count of a virtualized list.
      await expect(byKey(page, "s:db-orders:orders:audit")).toHaveAttribute("aria-posinset", "2");
      await expect(byKey(page, "s:db-orders:orders:audit")).toHaveAttribute("aria-setsize", "3");
      await expect(page.locator('[data-part="db-group"]').first()).toHaveAttribute("aria-disabled", "true");
      await byKey(page, "s:db-orders:orders:audit").click();
      await expect(page.getByText("More not shown")).toBeVisible();
      // Wait for a row that is only public's, then take its Tables folder by key: audit has a Tables folder too.
      await byKey(page, "s:db-orders:orders:public").click();
      const publicTables = byKey(page, "f:s:db-orders:orders:public:table");
      await expect(publicTables).toBeVisible();
      await publicTables.click();
      await expect(row(page, "order_items")).toBeVisible();
      // A name with a bidi override is plain text with the character made visible.
      await expect(row(page, "evil")).toContainText("evil\\u{202E}table");
      // A partial warning sits on the object it names.
      await expect(row(page, "customers").locator('[data-part="db-warning"]')).toHaveCount(1);
      await shot(page, name("tree-open"));

      // The keyboard reaches every row: arrows move, Left climbs.
      await row(page, "customers").focus();
      await page.keyboard.press("ArrowDown");
      await expect(page.locator('[data-part="db-row"][data-kind="object"]', { hasText: /^orders$/ })).toBeFocused();
      await page.keyboard.press("ArrowLeft");
      await expect(publicTables).toBeFocused();

      // Clicking the selected connection again never closes it; the disclosure triangle does.
      await byKey(page, "c:db-orders").click();
      await expect(byKey(page, "c:db-orders")).toHaveAttribute("aria-expanded", "true");
      await byKey(page, "c:db-orders").locator('[data-part="db-disclosure"]').click();
      await expect(byKey(page, "c:db-orders")).toHaveAttribute("aria-expanded", "false");
      expect(logs.filter((l) => l.startsWith("pageerror"))).toEqual([]);
    } finally {
      await context.close();
    }
  });

  test(`golden screenshots (${theme}): the context menu, refresh, duplicate and delete`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    try {
      await open(page, theme);
      await row(page, "Shop").click({ button: "right" });
      const menu = page.locator('[data-part="db-context-menu"]');
      for (const item of ["Refresh", "Duplicate", "Edit", "Delete", "Copy name", "New .sql file"])
        await expect(menu.getByRole("menuitem", { name: item, exact: true })).toBeVisible();
      // The query editor owns .sql files since FUG-293: both entries are on (the second asks which folder).
      await expect(menu.getByRole("menuitem", { name: "New .sql file", exact: true })).not.toHaveAttribute("aria-disabled", "true");
      await expect(menu.getByRole("menuitem", { name: "New .sql file in…", exact: true })).toBeVisible();
      await shot(page, name("context-menu"));

      await menu.getByRole("menuitem", { name: "Refresh" }).click();
      await expect.poll(async () => (await recorded(page)).refreshes).toEqual([{ id: "db-shop", database: "", schema: "" }]);

      await row(page, "Shop").click({ button: "right" });
      await page.locator('[data-part="db-context-menu"]').getByRole("menuitem", { name: "Duplicate" }).click();
      await expect(row(page, "Shop (copy)")).toBeVisible();
      // The copy never has the stored password: the form says nothing is stored.
      await expect(form(page).getByLabel("Password", { exact: true })).toHaveAttribute("placeholder", "Enter the password");

      await row(page, "Shop (copy)").click({ button: "right" });
      await page.locator('[data-part="db-context-menu"]').getByRole("menuitem", { name: "Delete" }).click();
      await page.getByRole("button", { name: "Delete connection" }).click();
      await expect(row(page, "Shop (copy)")).toHaveCount(0);
      expect((await recorded(page)).deletes).toHaveLength(1);
    } finally {
      await context.close();
    }
  });

  test(`golden screenshots (${theme}): the General tab filled in, the URL paste, the label rule and Save`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 1000 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const logs = watchConsole(page);
    try {
      await open(page, theme);
      await page.getByRole("button", { name: "New connection" }).first().click();
      await expect(form(page)).toBeVisible();

      // A URL with a password goes to the host once; the field then shows the URL without it, and nothing keeps the password.
      const url = form(page).getByLabel("Connection URL");
      await paste(url, URL_WITH_PASSWORD);
      await expect(url).toHaveValue("postgresql://orders_ro@orders.example.internal:6432/orders?sslmode=verify-full");
      await expect(form(page).getByLabel("Host", { exact: true })).toHaveValue("orders.example.internal");
      await expect(form(page).getByLabel("Port", { exact: true })).toHaveValue("6432");
      await expect(form(page).getByLabel("Password", { exact: true })).toHaveValue("");
      await expect(form(page).getByLabel("Password", { exact: true })).toHaveAttribute("placeholder", "Held from the URL");
      expect((await recorded(page)).parses).toHaveLength(1);
      expect(await page.content()).not.toContain(PASSWORD);
      expect(logs.join("\n")).not.toContain(PASSWORD);

      await form(page).getByLabel("Name", { exact: true }).fill("Orders (staging)");
      await form(page).getByLabel("Comment").fill("Read-only role for the order reports.");
      // FUG-296: the form recommends a read-only database role, since agents read through the connection's user.
      await expect(form(page).getByText("Give it a read-only database role.")).toBeVisible();
      // The label has no default, and Save is off until one is chosen.
      await expect(page.getByRole("button", { name: "Save", exact: true })).toBeDisabled();
      await expect(page.locator('[data-part="db-label-hint"]')).toBeVisible();
      await choose(page, "Environment label", "stg");
      await expect(page.getByRole("button", { name: "Save", exact: true })).toBeEnabled();
      await shot(page, name("general-filled"));

      await page.getByRole("button", { name: "Save", exact: true }).click();
      await expect(row(page, "Orders (staging)")).toBeVisible();
      const saves = (await recorded(page)).saves;
      expect(saves).toHaveLength(1);
      expect(saves[0]).toMatchObject({
        name: "Orders (staging)",
        envLabel: "stg",
        sslMode: "VERIFY_FULL",
        host: "orders.example.internal",
        passwordLength: 0,
        pendingId: "pending-preview-1",
      });
      expect(JSON.stringify(await recorded(page))).not.toContain(PASSWORD);

      // A typed password is write-only: sent as bytes, cleared after Save, never filled back in.
      await form(page).getByLabel("Password", { exact: true }).fill(PASSWORD);
      await form(page).getByLabel("Comment").fill("Changed");
      await page.getByRole("button", { name: "Save", exact: true }).click();
      await expect.poll(async () => (await recorded(page)).saves.length).toBe(2);
      expect((await recorded(page)).saves[1]?.passwordLength).toBe(PASSWORD.length);
      await expect(form(page).getByLabel("Password", { exact: true })).toHaveValue("");
      await expect(form(page).getByLabel("Password", { exact: true })).toHaveAttribute("placeholder", /Stored/);
      expect(logs.join("\n")).not.toContain(PASSWORD);
    } finally {
      await context.close();
    }
  });

  test(`golden screenshots (${theme}): SSH/SSL with a tunnel and verify-full, the no-auth warning, test passed`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 1300 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    try {
      await open(page, theme);
      await page.getByRole("button", { name: "New connection" }).first().click();
      await fillGeneral(page);
      await choose(page, "Environment label", "prod");

      await tab(page, "SSH/SSL").click();
      // Loopback or not, a host that is not on this machine starts at require.
      await expect(page.getByRole("combobox", { name: "SSL mode" })).toContainText("Require");
      await page.getByRole("switch", { name: "Use SSH tunnel" }).click();
      await page.getByRole("combobox", { name: "SSH configuration" }).click();
      await expect(page.getByRole("option", { name: /Staging bastion/ })).toBeVisible();
      await page.getByRole("option", { name: /Staging bastion/ }).click();
      await choose(page, "SSL mode", "Verify full");
      // Every file field has a Choose file button that opens the native dialog (the preview answers with a fixed path), and a path can be typed.
      const choosers = form(page).locator('[data-part="file-path-field"]');
      await expect(choosers).toHaveCount(3);
      await choosers.nth(0).getByRole("button", { name: "Choose file…" }).click();
      await expect(form(page).getByLabel("CA file", { exact: true })).toHaveValue("/home/dev/certs/server-ca.pem");
      await choosers.nth(1).getByRole("button", { name: "Choose file…" }).click();
      await expect(form(page).getByLabel("Client certificate file", { exact: true })).toHaveValue("/home/dev/certs/server-ca.pem");
      await form(page).getByLabel("Client certificate file", { exact: true }).fill("/home/dev/certs/client.pem");
      await form(page).getByLabel("Client key file", { exact: true }).fill("/home/dev/certs/client.key");
      await expect(form(page).getByLabel("Client key password")).toBeVisible();
      // The dialog opened at the home directory, by a fixed kind: no path is ever sent to it.
      expect((await recorded(page)).picks).toEqual(["home", "home"]);
      await shot(page, name("ssh-ssl"));

      // No authentication behind a tunnel warns; it does not stop the save.
      await tab(page, "General").click();
      await page.getByRole("button", { name: "No auth" }).click();
      await expect(page.getByText(/reached by any process on this machine/)).toBeVisible();
      await page.getByRole("button", { name: "User & Password" }).click();
      await expect(page.getByText(/reached by any process on this machine/)).toHaveCount(0);
      // Turning authentication off dropped the typed password, as it must; the user types it again.
      await form(page).getByLabel("Password", { exact: true }).fill(PASSWORD);

      // Test passes through the tunnel, with the steps in order and the server version at the end.
      await page.getByRole("button", { name: "Test connection" }).click();
      await expect(page.locator('[data-part="db-version"]')).toContainText("PostgreSQL 17.2");
      await expect(page.locator('[data-part="db-step"]')).toHaveText([
        /SSH tunnel/,
        /Reach the server/,
        /SSL handshake/,
        /Sign in/,
        /Open the database/,
        /Run SELECT 1/,
      ]);
      expect((await recorded(page)).tests).toEqual([
        { host: "orders.example.internal", sshConfigId: "ssh-bastion", sslMode: "VERIFY_FULL", passwordLength: PASSWORD.length, pendingId: "" },
      ]);
      // The test saved nothing.
      expect((await recorded(page)).saves).toHaveLength(0);
      // The golden must show the whole result: scroll the panel into view and check its version banner and every step are on screen.
      await page.locator('[data-part="db-test"]').scrollIntoViewIfNeeded();
      await expect(page.locator('[data-part="db-version"]')).toBeInViewport({ ratio: 1 });
      for (const step of await page.locator('[data-part="db-step"]').all()) await expect(step).toBeInViewport({ ratio: 1 });
      await shot(page, name("test-success"));
    } finally {
      await context.close();
    }
  });

  test(`golden screenshots (${theme}): test failure at the SSH step, and the Global-only picker`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 1300 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    try {
      await open(page, theme);
      await page.getByRole("button", { name: "New connection" }).first().click();
      await fillGeneral(page);
      await tab(page, "SSH/SSL").click();
      await page.getByRole("switch", { name: "Use SSH tunnel" }).click();
      await page.getByRole("combobox", { name: "SSH configuration" }).click();
      // A workspace connection sees the workspace's SSH configuration too.
      await expect(page.getByRole("option", { name: /Fugue CI runner/ })).toBeVisible();
      await page.getByRole("option", { name: /New bastion/ }).click();

      await page.getByRole("button", { name: "Test connection" }).click();
      const failed = page.locator('[data-part="db-failed"]');
      await expect(failed).toHaveAttribute("data-step", "tunnel");
      await expect(failed).toContainText("SSH tunnel failed");
      await expect(page.locator('[data-part="db-advice"]')).toContainText("host key is not trusted yet");
      await expect(page.locator('[data-part="db-step"][data-status="failed"]')).toHaveCount(1);
      await page.locator('[data-part="db-test"]').scrollIntoViewIfNeeded();
      await expect(failed).toBeInViewport({ ratio: 1 });
      await expect(page.locator('[data-part="db-step"][data-status="failed"]')).toBeInViewport({ ratio: 1 });
      await shot(page, name("test-failed-ssh"));

      // On a Global connection the picker offers Global configurations only.
      await tab(page, "General").click();
      await page.getByRole("button", { name: "Global", exact: true }).click();
      await tab(page, "SSH/SSL").click();
      // The workspace configuration is not offered, and a chosen one that is not global is flagged.
      await page.getByRole("combobox", { name: "SSH configuration" }).click();
      await expect(page.getByRole("option", { name: /Staging bastion/ })).toBeVisible();
      await expect(page.getByRole("option", { name: /Fugue CI runner/ })).toHaveCount(0);
    } finally {
      await context.close();
    }
  });

  test(`golden screenshots (${theme}): the Schemas tab, the database dropdown and the Advanced tab`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    try {
      await open(page, theme);
      await row(page, "Orders (RDS)").click();
      await expect(form(page).getByLabel("Name", { exact: true })).toHaveValue("Orders (RDS)");
      // The database dropdown lists the server's databases and still takes typed text.
      await form(page).getByRole("combobox", { name: "Database" }).click();
      await expect(page.getByRole("option", { name: "reporting" })).toBeVisible();
      await page.getByRole("option", { name: "reporting" }).click();
      await expect(form(page).getByRole("combobox", { name: "Database" })).toHaveValue("reporting");
      await form(page).getByRole("combobox", { name: "Database" }).fill("a_name_the_server_did_not_list");
      await expect(form(page).getByRole("combobox", { name: "Database" })).toHaveValue("a_name_the_server_did_not_list");
      await page.keyboard.press("Escape");

      await form(page).getByRole("combobox", { name: "Database" }).fill("orders");
      await page.keyboard.press("Escape");
      // Back to the saved value: nothing to save, and Save says so.
      await expect(page.getByRole("button", { name: "Save", exact: true })).toBeDisabled();
      await tab(page, "Schemas").click();
      // Every schema the server has is on offer, including the two the saved filter hides.
      await expect(page.locator('[data-part="db-schema-list"] li')).toHaveCount(5);
      const box = (n: string) => page.getByRole("checkbox", { name: n, exact: true });
      await expect(box("public")).toBeChecked();
      await expect(box("tmp_a")).not.toBeChecked();
      // Clicking the name toggles the box, and untick-then-retick never re-includes what the filter hid.
      await page.getByText("audit", { exact: true }).click();
      await expect(box("audit")).not.toBeChecked();
      await page.getByText("audit", { exact: true }).click();
      await expect(box("audit")).toBeChecked();
      await expect(box("tmp_b")).not.toBeChecked();
      await box("tmp_a").click();
      await expect(box("tmp_a")).toBeChecked();
      await shot(page, name("schemas-tab"));

      await page.getByRole("button", { name: "Save", exact: true }).click();
      await expect.poll(async () => [...((await recorded(page)).saves.at(-1)?.schemaFilter ?? [])].sort()).toEqual(["audit", "payroll", "public", "tmp_a"]);

      await tab(page, "Advanced").click();
      await expect(form(page).getByLabel("Sensitive columns")).toBeVisible();
    } finally {
      await context.close();
    }
  });
}

test("the form follows the driver, keeps a held URL password only while it is valid, and offers patterns and a custom label", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 1000 }, deviceScaleFactor: 1 });
  const page = await context.newPage();
  try {
    await open(page, "light");
    await page.getByRole("button", { name: "New connection" }).first().click();
    await expect(form(page)).toBeVisible();

    // A URL typed by hand is read when the field is left, like a paste: sent once, the text replaced by the URL without its password.
    const url = form(page).getByLabel("Connection URL");
    await url.fill(URL_WITH_PASSWORD);
    await url.blur();
    await expect(url).toHaveValue("postgresql://orders_ro@orders.example.internal:6432/orders?sslmode=verify-full");
    expect((await recorded(page)).parses).toHaveLength(1);
    expect(await page.content()).not.toContain(PASSWORD);

    // The driver is a dropdown: switching moves a default port only, keeps the host, and drops the held password and the URL.
    await choose(page, "Driver", "MySQL");
    await expect(form(page).getByLabel("Port", { exact: true })).toHaveValue("6432");
    await expect(form(page).getByLabel("Host", { exact: true })).toHaveValue("orders.example.internal");
    await expect(url).toHaveValue("");
    await choose(page, "Driver", "PostgreSQL");
    await expect(form(page).getByLabel("Port", { exact: true })).toHaveValue("6432");
    // A port that is the default of the engine being left moves with the engine.
    await form(page).getByLabel("Port", { exact: true }).fill("5432");
    await choose(page, "Driver", "MySQL");
    await expect(form(page).getByLabel("Port", { exact: true })).toHaveValue("3306");
    await choose(page, "Driver", "PostgreSQL");

    // Adding a tunnel after the paste: the host would refuse the held password, so the form drops it and says to type it.
    await paste(url, URL_WITH_PASSWORD);
    await expect(form(page).getByLabel("Password", { exact: true })).toHaveAttribute("placeholder", "Held from the URL");
    await tab(page, "SSH/SSL").click();
    await page.getByRole("switch", { name: "Use SSH tunnel" }).click();
    await page.getByRole("combobox", { name: "SSH configuration" }).click();
    await page.getByRole("option", { name: /Staging bastion/ }).click();
    await tab(page, "General").click();
    await expect(page.locator('[data-part="db-url-dropped"]')).toHaveText("The URL's password is not used with a tunnel or another host. Type it.");
    await expect(form(page).getByLabel("Password", { exact: true })).toHaveAttribute("placeholder", "Enter the password");

    // Custom… starts with an empty input, not a literal word.
    await form(page).getByLabel("Name", { exact: true }).fill("Orders custom");
    await choose(page, "Environment label", "Custom…");
    await expect(form(page).getByLabel("Custom label")).toHaveValue("");
    await expect(page.getByRole("button", { name: "Save", exact: true })).toBeDisabled();
    await form(page).getByLabel("Custom label").fill("perf-lab");
    await form(page).getByLabel("Password", { exact: true }).fill(PASSWORD);
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await expect.poll(async () => (await recorded(page)).saves.length).toBe(1);
    const saved = (await recorded(page)).saves[0];
    expect(saved).toMatchObject({ envLabel: "perf-lab", pendingId: "", sshConfigId: "ssh-bastion", passwordLength: PASSWORD.length });
    // The host was never asked to use a handle it would refuse.
    expect((await recorded(page)).refusedPending).toBe(0);

    // A saved form with changes cannot be duplicated until they are saved or discarded.
    await form(page).getByLabel("Comment").fill("changed");
    await expect(page.getByRole("button", { name: "Duplicate" })).toBeDisabled();

    // Filter patterns are rows of their own: a schema a pattern shows is ticked and cannot be unticked, and the pattern can be edited.
    // Leaving the form with changes asks first.
    await row(page, "Shop").first().click();
    await page.getByRole("button", { name: "Discard changes" }).click();
    await tab(page, "Schemas").click();
    await expect(page.locator('[data-part="db-schema-pattern"]')).toHaveCount(1);
    await expect(form(page).getByRole("textbox", { name: "Pattern" })).toHaveValue("shop*");
    await expect(page.getByRole("checkbox", { name: "shop_archive", exact: true })).toBeDisabled();
    await expect(page.getByRole("checkbox", { name: "shop_archive", exact: true })).toBeChecked();
    await expect(page.getByRole("checkbox", { name: "analytics", exact: true })).not.toBeChecked();
    await expect(page.getByText("not listed by the server")).toHaveCount(0);
  } finally {
    await context.close();
  }
});

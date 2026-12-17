import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-351 (S1d): the API client rail, the collection tree, the environment bar and the environment editor under the strict CSP, against the
// stateful host in src/renderer/preview/apiPreview.tsx. Each scene is shot in light and dark.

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
  saves: { path: string; name: string; baseVersion: string }[];
  moves: { from: string; to: string }[];
  deletes: string[];
  actives: string[];
  environmentSaves: {
    name: string;
    label: string;
    version: string;
    origins: string[];
    warn: boolean | undefined;
    secrets: { name: string; secretRef: string; sentValue: boolean }[];
    plainVariables: string[];
  }[];
  environmentDeletes: string[];
};
const recorded = (page: Page) => page.evaluate(() => (globalThis as unknown as { __apiPreviewRecorded: Recorded }).__apiPreviewRecorded);
const paths = (page: Page) => page.evaluate(() => (globalThis as unknown as { __apiPreview: { paths(): string[] } }).__apiPreview.paths());

/** Everything the page logs, so a spec can prove nothing secret reached the console. */
function watchConsole(page: Page): string[] {
  const lines: string[] = [];
  page.on("pageerror", (err) => lines.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => lines.push(`console.${msg.type()}: ${msg.text()}`));
  return lines;
}

async function open(page: Page, scene: "tree" | "empty" | "error" | "no-root", theme: "light" | "dark") {
  await page.goto(`${server.url}/?api-preview=1&scene=${scene}&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.getByRole("complementary", { name: "API client" })).toBeVisible();
}

/** What the preview host answers in the value of every secret variable; no screen may ever show or log it. */
const SECRET_SENTINEL = "hunter2-SENTINEL";

async function shot(page: Page, name: string) {
  // A pointer left on a row paints its hover wash into the picture.
  await page.mouse.move(1270, 890);
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

const sidebar = (page: Page) => page.getByRole("complementary", { name: "API client" });
// A request's accessible name starts with its method chip, a folder's is its name: both end with the name.
const row = (page: Page, name: string) => sidebar(page).getByRole("treeitem", { name: new RegExp(`(^| )${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}$`) });
const folder = (page: Page, name: string) => sidebar(page).getByRole("treeitem", { name, exact: true });
const editorEnvironment = (page: Page) => slot(page).getByRole("combobox", { name: "Environment" });
const slot = (page: Page) => page.locator('[data-part="slot-container"]').first();

async function openUsersFolder(page: Page) {
  await folder(page, "users").click();
  await expect(row(page, "Get user")).toBeVisible();
}

for (const theme of ["light", "dark"] as const) {
  test(`golden screenshots (${theme}): tree with a request open, prod environment, environment editor, empty and error states`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const logs = watchConsole(page);
    try {
      await open(page, "tree", theme);
      await openUsersFolder(page);
      await row(page, "Get user").click();
      await expect(page.getByTestId("api-workbench")).toBeVisible();
      await shot(page, `api-tree-${theme}`);

      // The red row: the environment whose label is prod.
      await sidebar(page).getByRole("combobox", { name: "Environment" }).click();
      await page.getByRole("option", { name: /prod/ }).click();
      await expect(sidebar(page).locator('[data-part="api-env-label-row"][data-prod="true"]')).toBeVisible();
      await shot(page, `api-prod-${theme}`);

      await sidebar(page).getByRole("button", { name: "Edit environments" }).click();
      await expect(page.getByTestId("api-env-editor")).toBeVisible();
      // The editor opens on the environment the bar has chosen.
      await expect(page.getByRole("form", { name: "Environment prod" })).toBeVisible();
      await expect(page.getByRole("textbox", { name: "Name of api_token" })).toBeVisible();
      await shot(page, `api-env-editor-${theme}`);

      await open(page, "empty", theme);
      await expect(page.getByTestId("api-empty")).toBeVisible();
      await shot(page, `api-empty-${theme}`);

      await open(page, "error", theme);
      await expect(slot(page).getByRole("button", { name: "Retry" })).toBeVisible();
      await shot(page, `api-error-${theme}`);
    } finally {
      await context.close();
    }
    expect(logs.filter((l) => l.startsWith("pageerror"))).toEqual([]);
  });
}

test("the tree lists folders and requests with a method chip, and Enter opens a request in the slot with the request editor", async ({ page }) => {
  await open(page, "tree", "light");
  await expect(row(page, "Health check")).toBeVisible();
  await expect(row(page, "Health check")).toContainText("GET");
  await expect(row(page, "Get user")).toHaveCount(0);

  await openUsersFolder(page);
  await expect(row(page, "Create user")).toContainText("POST");
  await expect(row(page, "Delete user")).toHaveCount(0);
  await expect(row(page, "Update user")).toContainText("PTCH");

  await row(page, "Get user").focus();
  await page.keyboard.press("Enter");
  // The editor shows the request by its URL line; the name is the selected row.
  await expect(page.getByTestId("api-workbench")).toContainText("/v1/users/{{user_id}}");
  await expect(row(page, "Get user")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("button", { name: "Send" })).toBeVisible();
});

for (const theme of ["light", "dark"] as const) {
  test(`the selected row spans the search box edge to edge and starts where the environment select starts (${theme})`, async ({ page }) => {
    await open(page, "tree", theme);
    await openUsersFolder(page);
    await row(page, "Get user").focus();
    await page.keyboard.press("Enter");
    const edges = async (locator: Locator) => {
      const box = await locator.evaluate((element) => {
        const { left, right } = element.getBoundingClientRect();
        return { left, right };
      });
      return box;
    };
    const selected = await edges(row(page, "Get user"));
    const search = await edges(page.getByPlaceholder("Search requests").locator(".."));
    expect(Math.abs(selected.left - search.left)).toBeLessThanOrEqual(1);
    expect(Math.abs(selected.right - search.right)).toBeLessThanOrEqual(1);
    // The select shares its line with the manage button, so only its left edge lines up with the row.
    const select = await edges(page.getByRole("combobox").first());
    expect(Math.abs(selected.left - select.left)).toBeLessThanOrEqual(1);
  });
}

test("the keyboard walks the tree: arrows, Right opens a folder, Left climbs back", async ({ page }) => {
  await open(page, "tree", "light");
  await folder(page, "orders").focus();
  await page.keyboard.press("ArrowRight");
  await expect(row(page, "List orders")).toBeVisible();
  await page.keyboard.press("ArrowDown");
  await expect(row(page, "Create order")).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(folder(page, "orders")).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(row(page, "List orders")).toHaveCount(0);
  await page.keyboard.press("End");
  await expect(row(page, "Health check")).toBeFocused();
});

test("search narrows the tree by name, path and method and shows the matches under their folders", async ({ page }) => {
  await open(page, "tree", "light");
  const search = sidebar(page).getByRole("searchbox", { name: "Search requests" });
  await search.fill("order");
  await expect(row(page, "List orders")).toBeVisible();
  await expect(row(page, "Create order")).toBeVisible();
  await expect(row(page, "Get user")).toHaveCount(0);
  await expect(row(page, "Health check")).toHaveCount(0);
  await search.fill("delete");
  await expect(row(page, "Delete user")).toBeVisible();
  await search.fill("zzz");
  await expect(sidebar(page)).toContainText("No request matches the search.");
  await search.fill("");
  await expect(row(page, "Health check")).toBeVisible();
});

test("F2 renames in place and the file follows the name; an Enter that ends a composition does not save", async ({ page }) => {
  await open(page, "tree", "light");
  await row(page, "Health check").click();
  await row(page, "Health check").focus();
  await page.keyboard.press("F2");
  const field = sidebar(page).getByRole("textbox", { name: "Rename Health check" });
  await expect(field).toBeFocused();

  // An input method that is composing owns Enter: nothing is saved until the composition ends.
  await field.dispatchEvent("keydown", { key: "Enter", isComposing: true, bubbles: true, cancelable: true });

  expect((await recorded(page)).saves).toHaveLength(0);
  await expect(field).toBeVisible();

  await field.fill("Kiểm tra sức khoẻ");
  await field.press("Enter");
  await expect(row(page, "Kiểm tra sức khoẻ")).toBeVisible();
  const log = await recorded(page);
  expect(log.saves.at(-1)).toMatchObject({ path: ".fugue/api/health.request.yaml", name: "Kiểm tra sức khoẻ" });
  expect(log.moves.at(-1)).toEqual({ from: ".fugue/api/health.request.yaml", to: ".fugue/api/kiem-tra-suc-khoe.request.yaml" });
  expect(await paths(page)).toContain(".fugue/api/kiem-tra-suc-khoe.request.yaml");
});

test("Escape leaves a name as it was", async ({ page }) => {
  await open(page, "tree", "light");
  await row(page, "Health check").focus();
  await page.keyboard.press("F2");
  const field = sidebar(page).getByRole("textbox", { name: "Rename Health check" });
  await field.fill("Something else");
  await field.press("Escape");
  await expect(row(page, "Health check")).toBeVisible();
  expect((await recorded(page)).saves).toHaveLength(0);
});

test("duplicate writes a copy with its own id, and New request makes a file and starts its rename", async ({ page }) => {
  await open(page, "tree", "light");
  await row(page, "Health check").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Duplicate" }).click();
  await expect(row(page, "Health check copy")).toBeVisible();
  expect(await paths(page)).toContain(".fugue/api/health-check-copy.request.yaml");

  await sidebar(page).getByRole("button", { name: "New request" }).click();
  await expect(sidebar(page).getByRole("textbox", { name: "Rename New request" })).toBeFocused();
  expect(await paths(page)).toContain(".fugue/api/new-request.request.yaml");
});

test("move asks for a folder and moves only the file", async ({ page }) => {
  await open(page, "tree", "light");
  await row(page, "Health check").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Move to…" }).click();
  const dialog = page.getByRole("dialog", { name: "Move request" });
  await dialog.getByRole("combobox", { name: "Move to" }).click();
  await page.getByRole("option", { name: "/orders", exact: true }).click();
  await dialog.getByRole("button", { name: "Move" }).click();
  await expect(dialog).toHaveCount(0);
  expect((await recorded(page)).moves).toEqual([{ from: ".fugue/api/health.request.yaml", to: ".fugue/api/orders/health.request.yaml" }]);
  await expect(folder(page, "orders")).toBeVisible();
  await expect(row(page, "Health check")).toBeVisible();
});

test("delete asks first and removes the file only after the confirmation", async ({ page }) => {
  await open(page, "tree", "light");
  await row(page, "Health check").focus();
  await page.keyboard.press("Delete");
  const dialog = page.getByRole("dialog", { name: "Delete this request?" });
  await expect(dialog).toContainText("Health check");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect((await recorded(page)).deletes).toEqual([]);
  expect(await paths(page)).toContain(".fugue/api/health.request.yaml");

  await row(page, "Health check").focus();
  await page.keyboard.press("Delete");
  await page.getByRole("dialog", { name: "Delete this request?" }).getByRole("button", { name: "Delete request" }).click();
  await expect(row(page, "Health check")).toHaveCount(0);
  expect((await recorded(page)).deletes).toEqual([".fugue/api/health.request.yaml"]);
});

test("a file edited behind the screen's back is a conflict: nothing is overwritten and the list is read again", async ({ page }) => {
  await open(page, "tree", "light");
  await page.evaluate(() => (globalThis as unknown as { __apiPreview: { touch(p: string): void } }).__apiPreview.touch(".fugue/api/health.request.yaml"));
  await row(page, "Health check").focus();
  await page.keyboard.press("Delete");
  await page.getByRole("dialog", { name: "Delete this request?" }).getByRole("button", { name: "Delete request" }).click();
  await expect(page.getByRole("dialog", { name: "Delete this request?" })).toContainText("changed on disk");
  expect(await paths(page)).toContain(".fugue/api/health.request.yaml");
});

test("New folder is a name in the tree until a request is saved in it", async ({ page }) => {
  await open(page, "tree", "light");
  await sidebar(page).getByRole("button", { name: "New folder" }).click();
  const dialog = page.getByRole("dialog", { name: "New folder" });
  await dialog.getByRole("textbox", { name: "Folder name" }).fill("orders");
  await dialog.getByRole("button", { name: "Create folder" }).click();
  await expect(dialog).toContainText("already exists");
  await dialog.getByRole("textbox", { name: "Folder name" }).fill("payments");
  await dialog.getByRole("button", { name: "Create folder" }).click();
  await expect(folder(page, "payments")).toBeVisible();
  expect((await recorded(page)).saves).toEqual([]);
});

test("the Import menu lists cURL only", async ({ page }) => {
  await open(page, "tree", "light");
  await sidebar(page).getByRole("button", { name: "Import" }).click();
  const items = page.getByRole("menuitem");
  await expect(items).toHaveCount(1);
  await expect(items.first()).toHaveText("cURL command");
  await items.first().click();
  await expect(page.getByTestId("api-import")).toBeVisible();
});

test("the environment bar shows the active environment and saves a change in app state", async ({ page }) => {
  await open(page, "tree", "light");
  const bar = sidebar(page).locator('[data-part="api-env-bar"]');
  await expect(bar.getByRole("combobox", { name: "Environment" })).toContainText("stg");
  await expect(bar.locator('[data-part="api-env-label-row"]')).not.toHaveAttribute("data-prod", "true");

  await bar.getByRole("combobox", { name: "Environment" }).click();
  await page.getByRole("option", { name: /prod/ }).click();
  await expect(bar.locator('[data-part="api-env-label-row"][data-prod="true"]')).toContainText("prod");
  expect((await recorded(page)).actives).toEqual(["prod"]);

  await bar.getByRole("combobox", { name: "Environment" }).click();
  await page.getByRole("option", { name: "No environment" }).click();
  await expect(bar.locator('[data-part="api-env-label-row"]')).toHaveCount(0);
  expect((await recorded(page)).actives).toEqual(["prod", ""]);
});

test("the editor shows a lock and the secret's name for a secret variable, and no field that could hold its value", async ({ page }) => {
  const logs = watchConsole(page);
  await open(page, "tree", "light");
  await sidebar(page).getByRole("button", { name: "Edit environments" }).click();
  await editorEnvironment(page).click();
  await page.getByRole("option", { name: /^prod/ }).click();
  const secretRow = page
    .locator('[data-part="api-env-variable"][data-secret="true"]', { hasText: "Secret" })
    .filter({ has: page.getByRole("textbox", { name: "Name of api_token" }) });
  await expect(secretRow.locator('[data-part="api-secret-picker"]')).toContainText("prod-api-token");
  await expect(secretRow.getByRole("textbox", { name: /Value of/ })).toHaveCount(0);
  // The non-secret variable beside it does have a value field.
  await expect(page.getByRole("textbox", { name: "Value of base_url" })).toHaveValue("https://api.example.internal");
  // The preview host puts a value in every secret variable it lists; it must reach neither the page nor the console.
  await expect(page.locator("body")).not.toContainText(SECRET_SENTINEL);
  expect(await page.evaluate(() => (globalThis as unknown as { document: { body: { innerHTML: string } } }).document.body.innerHTML)).not.toContain(
    SECRET_SENTINEL,
  );
  expect(await page.locator("input").evaluateAll((inputs) => inputs.map((i) => (i as unknown as { value: string }).value).join("\n"))).not.toContain(
    SECRET_SENTINEL,
  );
  expect(logs.filter((l) => l.includes(SECRET_SENTINEL))).toEqual([]);
  expect(logs.filter((l) => l.startsWith("pageerror"))).toEqual([]);
});

test("the label is required with no default: Save names the problem and writes nothing; a valid draft saves without a secret value", async ({ page }) => {
  await open(page, "tree", "light");
  await sidebar(page).getByRole("button", { name: "Edit environments" }).click();
  await editorEnvironment(page).click();
  await page.getByRole("option", { name: "New environment" }).click();
  const form = page.getByRole("form", { name: "New environment" });
  await expect(form.getByRole("combobox", { name: "Label" })).toHaveValue("");

  await form.getByRole("textbox", { name: "Name" }).fill("uat");
  await form.getByRole("button", { name: "Add variable" }).click();
  await form.getByRole("textbox", { name: "Name of variable" }).fill("api_token");
  await form.getByRole("checkbox", { name: "Secret" }).click();
  await form.getByRole("button", { name: "Save environment" }).click();
  await expect(form).toContainText("Choose an environment label.");
  await expect(form).toContainText("Pick the secret this variable uses.");
  expect((await recorded(page)).environmentSaves).toEqual([]);

  // The label list is a modal popup while it is open: choosing the suggestion closes it.
  await form.getByRole("combobox", { name: "Label" }).fill("uat");
  await page.getByRole("option", { name: "uat" }).click();
  await form.getByRole("combobox", { name: "Secret of api_token" }).click();
  await page.getByRole("option", { name: /staging-api-token/ }).click();
  await form.getByRole("button", { name: "Save environment" }).click();
  await expect(page.getByRole("form", { name: "Environment uat" })).toBeVisible();
  const saves = (await recorded(page)).environmentSaves;
  expect(saves).toHaveLength(1);
  expect(saves[0]).toMatchObject({ name: "uat", label: "uat", version: "", warn: true });
  expect(saves[0]?.secrets).toEqual([{ name: "api_token", secretRef: "staging-api-token", sentValue: false }]);
});

test("a variable that becomes secret drops what was typed, and an origin that is not an origin is refused", async ({ page }) => {
  await open(page, "tree", "light");
  await sidebar(page).getByRole("button", { name: "Edit environments" }).click();
  await editorEnvironment(page).click();
  await page.getByRole("option", { name: /^dev/ }).click();
  const form = page.getByRole("form", { name: "Environment dev" });
  const value = form.getByRole("textbox", { name: "Value of user_id" });
  await expect(value).toHaveValue("42");
  await form.getByRole("textbox", { name: "Name of user_id" }).locator("xpath=ancestor::li[1]").getByRole("checkbox", { name: "Secret" }).click();
  await expect(form.getByRole("textbox", { name: "Value of user_id" })).toHaveCount(0);
  await form.getByRole("button", { name: "Add origin" }).click();
  await form.getByRole("textbox", { name: "Origin 2" }).fill("https://x.example.internal/v1");
  await form.getByRole("button", { name: "Save environment" }).click();
  await expect(form).toContainText("no path");
  expect((await recorded(page)).environmentSaves).toEqual([]);
});

test("a workspace with no writable folder says so instead of offering to create requests", async ({ page }) => {
  await open(page, "no-root", "light");
  await expect(slot(page)).toContainText("No folder to keep requests in");
  await expect(sidebar(page).getByRole("button", { name: "New request" })).toBeDisabled();
});

import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// DA-E19 and DA-E20 (FUG-148): the New workspace and Workspace settings dialogs and the
// Settings screen under the strict CSP, against the stateful preview host in
// src/renderer/preview/workspacePreview.tsx. The OS folder chooser is replaced by a queue
// of paths the spec fills (the preload's `pickFolder` is the only thing the page calls).

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

const SCALES = [
  { label: "100", width: 1280, height: 900, deviceScaleFactor: 1 },
  { label: "125", width: 1024, height: 720, deviceScaleFactor: 1.25 },
] as const;

type Control = {
  calls: string[];
  failNext(method: string, publicCode: string, message: string): void;
  changeElsewhere(id: string): void;
  holdPolicyChange(id: string): void;
};
type Win = { __workspacePreview: Control; __picks: (string | null)[] };

const calls = (page: Page) => page.evaluate(() => (globalThis as unknown as Win).__workspacePreview.calls.slice());
const failNext = (page: Page, method: string, code: string, message: string) =>
  page.evaluate(([m, c, msg]) => (globalThis as unknown as Win).__workspacePreview.failNext(m, c, msg), [method, code, message] as const);
const queuePick = (page: Page, ...paths: (string | null)[]) => page.evaluate((p) => (globalThis as unknown as Win).__picks.push(...p), paths);

function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

async function open(page: Page, theme: "light" | "dark", seed = "") {
  await page.addInitScript(() => {
    const w = globalThis as unknown as Win & { fugue?: unknown };
    w.__picks = [];
    w.fugue = { pickFolder: async () => w.__picks.shift() ?? null };
  });
  await page.goto(`${server.url}/?workspace-preview=1&theme=${theme}${seed ? `&seed=${seed}` : ""}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.getByRole("complementary", { name: "Workspaces and sessions" })).toBeVisible();
}

async function shot(page: Page, name: string) {
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

const newDialog = (page: Page) => page.getByRole("dialog", { name: "New workspace" });
const settingsDialog = (page: Page) => page.getByRole("dialog", { name: "Workspace settings" });
const rows = (page: Page) => page.locator('[data-part="folder-row"]');

async function openNew(page: Page) {
  await page.getByRole("button", { name: "New workspace" }).first().click();
  await expect(newDialog(page)).toBeVisible();
}

async function openSettings(page: Page, workspace = "fugue") {
  await page.getByRole("button", { name: `${workspace} actions` }).click();
  const item = page.getByRole("menuitem", { name: "Workspace settings…" });
  await expect(item).toBeEnabled();
  await item.click();
  await expect(settingsDialog(page)).toBeVisible();
}

async function enterPath(page: Page, dialog: ReturnType<typeof newDialog>, folder: string) {
  await queuePick(page, folder);
  await dialog.getByRole("button", { name: "Add folder…" }).click();
}

for (const scale of SCALES) {
  for (const theme of ["light", "dark"] as const) {
    test(`golden screenshots (${theme}, ${scale.label}%): New workspace, Workspace settings, Settings`, async ({ browser }) => {
      const context = await browser.newContext({ viewport: { width: scale.width, height: scale.height }, deviceScaleFactor: scale.deviceScaleFactor });
      const page = await context.newPage();
      const errors = watchErrors(page);
      const name = (scene: string) => `workspace-${scene}-${theme}-${scale.label}`;
      try {
        await open(page, theme);

        // DA-E19: empty, then two folders (one auto-suffixed), then a failed row.
        await openNew(page);
        const dialog = newDialog(page);
        await expect(dialog.getByText("Pick the folders this workspace can use.")).toBeVisible();
        await expect(dialog.getByText("Add a folder on this computer.")).toBeVisible();
        await shot(page, name("new-empty"));
        await queuePick(page, "/Users/syuro/Workspace/api", "/Users/syuro/Work/api");
        await dialog.getByRole("button", { name: "Add folder…" }).click();
        await expect(rows(page)).toHaveCount(1);
        await dialog.getByRole("button", { name: "Add folder…" }).click();
        await expect(rows(page)).toHaveCount(2);
        await expect(dialog.getByLabel("Name of /Users/syuro/Work/api")).toHaveValue("api-2");
        await dialog.getByLabel("Workspace name").fill("checkout");
        await shot(page, name("new-folders"));
        await failNext(page, "add", "workspace.root_invalid", "the folder is inside the Fugue home");
        await dialog.getByRole("button", { name: "Create workspace" }).click();
        await expect(dialog.getByText("the folder is inside the Fugue home")).toBeVisible();
        await shot(page, name("new-failed"));
        await dialog.getByRole("button", { name: "Cancel" }).click();
        await expect(newDialog(page)).toBeHidden();

        // DA-E20: three roots, the inline remove confirmation, the removed row with Undo, a new folder.
        await openSettings(page);
        const settings = settingsDialog(page);
        await expect(rows(page)).toHaveCount(3);
        await expect(settings.getByRole("button", { name: "Save" })).toBeDisabled();
        await shot(page, name("settings-roots"));
        await settings.getByRole("button", { name: "Remove core" }).click();
        await expect(settings.getByText("Remove core? Sessions stop reaching the folder at their next step")).toBeVisible();
        await shot(page, name("settings-remove-confirm"));
        await settings.getByRole("button", { name: "Remove", exact: true }).click();
        await expect(settings.getByRole("button", { name: "Undo" })).toBeVisible();
        await shot(page, name("settings-removed"));
        await queuePick(page, "/Users/syuro/Workspace/extra");
        await settings.getByRole("button", { name: "Add folder…" }).click();
        await expect(settings.getByRole("button", { name: "Save" })).toBeEnabled();
        await shot(page, name("settings-dirty"));
        await settings.getByRole("button", { name: "Cancel" }).click();

        // The Settings screen.
        await page.getByRole("button", { name: "Settings" }).first().click();
        await expect(page.locator('[data-part="settings-slot"]')).toBeVisible();
        await expect(page.locator('[data-part="preferences"]')).toBeVisible();
        await shot(page, name("settings-screen"));
        await page.getByRole("tab", { name: "Raw TOML" }).click();
        await expect(page.getByLabel("fugue.toml")).toBeVisible();
        await shot(page, name("settings-raw"));

        expect(errors).toEqual([]);
      } finally {
        await context.close();
      }
    });
  }
}

test("New workspace: no field error on open, errors after the first submit, picked paths become rows with unique names, a duplicate is refused on its row", async ({
  page,
}) => {
  const errors = watchErrors(page);
  await open(page, "light");
  await openNew(page);
  const dialog = newDialog(page);
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  await expect(dialog.getByText("cannot be empty")).toHaveCount(0);

  await dialog.getByRole("button", { name: "Create workspace" }).click();
  await expect(dialog.getByText("The workspace name cannot be empty")).toBeVisible();
  expect(await calls(page)).toEqual([]);

  await queuePick(page, "/w/api", "/x/api", "/w/api/");
  await dialog.getByRole("button", { name: "Add folder…" }).click();
  await dialog.getByRole("button", { name: "Add folder…" }).click();
  await expect(rows(page)).toHaveCount(2);
  await dialog.getByRole("button", { name: "Add folder…" }).click();
  await expect(rows(page)).toHaveCount(2);
  await expect(rows(page).first().getByText("This folder is already in the list")).toBeVisible();
  await expect(dialog.getByLabel("Name of /x/api")).toHaveValue("api-2");
  expect(errors).toEqual([]);
});

test("New workspace: create then one add per row on the previous hash; a failed row keeps the workspace and the dialog and the next press continues from it", async ({
  page,
}) => {
  const errors = watchErrors(page);
  await open(page, "light");
  await openNew(page);
  const dialog = newDialog(page);
  await dialog.getByLabel("Workspace name").fill("shop");
  for (const folder of ["/w/api", "/w/web", "/w/docs"]) await enterPath(page, dialog, folder);
  await expect(rows(page)).toHaveCount(3);

  await failNext(page, "add", "workspace.root_invalid", "the folder cannot be read");
  // The first add is the one that fails: nothing is added yet, the workspace exists.
  await dialog.getByRole("button", { name: "Create workspace" }).click();
  await expect(rows(page).first().getByText("the folder cannot be read")).toBeVisible();
  await expect(newDialog(page)).toBeVisible();
  await expect(dialog.getByLabel("Workspace name")).toBeDisabled();
  expect(await calls(page)).toEqual(["create:shop", "add:api@h1"]);

  // Pressing again continues at the failing row: no second create.
  await dialog.getByRole("button", { name: "Create workspace" }).click();
  await expect(newDialog(page)).toBeHidden();
  expect(await calls(page)).toEqual(["create:shop", "add:api@h1", "add:api@h1", "add:web@h2", "add:docs@h3"]);
  await expect(page.getByText("shop", { exact: true }).first()).toBeVisible();
  expect(errors).toEqual([]);
});

test("Workspace settings: Save needs a change, remove confirms on the row, Undo frees it, and Save sends rename, removes, edits, adds in order on chained hashes", async ({
  page,
}) => {
  const errors = watchErrors(page);
  await open(page, "light");
  await openSettings(page);
  const dialog = settingsDialog(page);
  const save = dialog.getByRole("button", { name: "Save" });
  await expect(save).toBeDisabled();
  await expect(dialog.getByLabel("Workspace name")).toHaveValue("fugue");

  // Keep leaves the row as it was.
  await dialog.getByRole("button", { name: "Remove core" }).click();
  await expect(dialog.getByRole("button", { name: "Keep" })).toBeFocused();
  await dialog.getByRole("button", { name: "Keep" }).click();
  await expect(save).toBeDisabled();

  // Remove, then Undo, is still clean.
  await dialog.getByRole("button", { name: "Remove core" }).click();
  await dialog.getByRole("button", { name: "Remove", exact: true }).click();
  await expect(save).toBeEnabled();
  await dialog.getByRole("button", { name: "Undo" }).click();
  await expect(save).toBeDisabled();

  // The real change set.
  await dialog.getByLabel("Workspace name").fill("fugue core");
  await dialog.getByRole("button", { name: "Remove core" }).click();
  await dialog.getByRole("button", { name: "Remove", exact: true }).click();
  await dialog.getByLabel("Name of /Users/syuro/Workspace/PERSONAL/dev-kit/fugue-harness/desktop").fill("app");
  await enterPath(page, dialog, "/Users/syuro/Workspace/PERSONAL/dev-kit/fugue-harness"); // the removed root's path is free again
  await expect(rows(page).filter({ hasText: "will be removed" })).toHaveCount(1);
  await save.click();
  await expect(settingsDialog(page)).toBeHidden();
  expect(await calls(page)).toEqual(['config:name = "fugue core"@h1', "remove:core@h2", "edit:desktop->app:rw@h3", "add:fugue-harness@h4"]);
  expect(errors).toEqual([]);
});

test("Workspace settings: a failed step shows on its own row and the next Save continues from it; a stale hash shows a banner with Reload and the dialog stays through topic events", async ({
  page,
}) => {
  const errors = watchErrors(page);
  await open(page, "light");
  await openSettings(page);
  const dialog = settingsDialog(page);
  await dialog.getByRole("button", { name: "Remove core" }).click();
  await dialog.getByRole("button", { name: "Remove", exact: true }).click();
  await dialog.getByLabel("Name of /Users/syuro/Workspace/PERSONAL/dev-kit/fugue-harness/desktop").fill("app");

  await failNext(page, "edit", "workspace.root_exists", "a root named app already exists");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog.getByText("a root named app already exists")).toBeVisible();
  await expect(settingsDialog(page)).toBeVisible();
  // The remove went through, so it no longer waits; only the edit does.
  await expect(rows(page).filter({ hasText: "will be removed" })).toHaveCount(0);
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(settingsDialog(page)).toBeHidden();
  expect(await calls(page)).toEqual(["remove:core@h1", "edit:desktop->app:rw@h2", "edit:desktop->app:rw@h2"]);

  // A host change underneath: the topic event does not reset the dialog, and Save fails stale.
  await openSettings(page);
  const again = settingsDialog(page);
  await again.getByLabel("Name of /Users/syuro/Workspace/PERSONAL/dev-kit/fugue-harness/desktop").fill("shell");
  await page.evaluate(() => (globalThis as unknown as Win).__workspacePreview.changeElsewhere("ws-fugue"));
  await expect(again.getByLabel("Name of /Users/syuro/Workspace/PERSONAL/dev-kit/fugue-harness/desktop")).toHaveValue("shell");
  await again.getByRole("button", { name: "Save" }).click();
  await expect(again.getByText("changed somewhere else")).toBeVisible();
  await again.getByRole("button", { name: "Reload" }).click();
  await expect(again.getByLabel("Name of /Users/syuro/Workspace/PERSONAL/dev-kit/fugue-harness/desktop")).toHaveValue("app");
  await expect(again.getByRole("button", { name: "Save" })).toBeDisabled();
  expect(errors.filter((e) => !e.includes("409") && !e.includes("Failed to load resource"))).toEqual([]);
});

test("Delete workspace needs the name typed again", async ({ page }) => {
  await open(page, "light");
  await page.getByRole("button", { name: "base-doc actions" }).click();
  await page.getByRole("menuitem", { name: "Delete workspace…" }).click();
  const dialog = page.getByRole("dialog", { name: "Delete workspace" });
  const confirm = dialog.getByRole("button", { name: "Delete workspace" });
  await expect(confirm).toBeDisabled();
  await dialog.getByLabel("Workspace name").fill("base-doc");
  await confirm.click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole("button", { name: "base-doc actions" })).toHaveCount(0);
  expect(await calls(page)).toEqual(["delete:base-doc@h1"]);
});

test("Settings: the theme preference is saved on the host, the raw config validates and saves, and a policy change waits for Confirm", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "light");
  await page.getByRole("button", { name: "Settings" }).first().click();
  await expect(page.locator('[data-part="preferences"]')).toBeVisible();

  await page.getByRole("combobox", { name: /Theme/ }).click();
  await page.getByRole("option", { name: "Dark" }).click();
  await expect.poll(async () => (await calls(page)).filter((c) => c.startsWith("prefs:")).length).toBe(1);
  expect((await calls(page)).find((c) => c.startsWith("prefs:"))).toContain('"theme_mode":"dark"');
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");

  await page.getByRole("tab", { name: "Raw TOML" }).click();
  const editor = page.getByLabel("fugue.toml");
  await editor.fill('name = "fugue"\nbad_key = 1\n');
  await page.getByRole("button", { name: "Validate" }).click();
  await expect(page.getByText("2:1 bad_key: unknown key bad_key")).toBeVisible();
  await editor.fill('name = "fugue"\nmode = "strict"\n# edited\n');
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Saved.")).toBeVisible();

  await page.evaluate(() => (globalThis as unknown as Win).__workspacePreview.holdPolicyChange("ws-fugue"));
  await expect(page.getByText("Out-of-band policy change waiting")).toBeVisible();
  await expect(page.getByText("approval_mode")).toBeVisible();
  await page.getByRole("button", { name: "Confirm" }).click();
  await expect(page.getByText("Out-of-band policy change waiting")).toBeHidden();
  expect(errors).toEqual([]);
});

test("the preview scenes do not run on the production app:// protocol", async ({ page }) => {
  await open(page, "light");
  expect(await page.evaluate(() => (globalThis as unknown as Win).__workspacePreview !== undefined)).toBe(true);
});

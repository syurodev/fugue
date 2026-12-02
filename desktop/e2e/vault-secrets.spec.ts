import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// DA-E17 (FUG-146): the vault and the write-only secret store under the strict CSP,
// against the preview host in src/renderer/preview/vaultPreview.tsx.

const PASSPHRASE = "preview passphrase 1";
const RECOVERY_KEY = "PREVIEW-RECOVERY-KEY-0000-1111-2222";
const LOCKED_BANNER = "Vault is locked — unlock to add, update, or delete secrets";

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

type Recorded = { puts: { name: string; scopeKind: string; scopeId: string; valueLength: number }[]; deletes: string[] };
const recorded = (page: Page) => page.evaluate(() => (globalThis as unknown as { __vaultPreviewRecorded: Recorded }).__vaultPreviewRecorded);

function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

async function open(page: Page, scene: "setup" | "locked" | "unlocked", theme: "light" | "dark") {
  await page.goto(`${server.url}/?vault-preview=1&scene=${scene}&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.locator('[data-part="vault-slot"]')).toBeVisible();
}

async function shot(page: Page, name: string) {
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

for (const scale of SCALES) {
  for (const theme of ["light", "dark"] as const) {
    test(`golden screenshots (${theme}, ${scale.label}%): setup, locked, unlocked, add, replace, delete`, async ({ browser }) => {
      const context = await browser.newContext({ viewport: { width: scale.width, height: scale.height }, deviceScaleFactor: scale.deviceScaleFactor });
      const page = await context.newPage();
      const errors = watchErrors(page);
      const name = (scene: string) => `vault-${scene}-${theme}-${scale.label}`;
      try {
        await open(page, "setup", theme);
        await expect(page.getByText("Create your vault")).toBeVisible();
        await shot(page, name("setup"));

        await open(page, "locked", theme);
        await expect(page.getByText(LOCKED_BANNER)).toBeVisible();
        await expect(page.getByText("OPENAI_API_KEY")).toBeVisible();
        await shot(page, name("locked"));

        await open(page, "unlocked", theme);
        await expect(page.getByText("STAGING_DB_URL")).toBeVisible();
        await shot(page, name("unlocked"));

        await page.getByRole("button", { name: "Add secret" }).click();
        await expect(page.getByRole("dialog", { name: "Add secret" })).toBeVisible();
        await page.getByLabel("Name").fill("NEW_TOKEN");
        await page.getByLabel("Secret value").fill("masked-value");
        await shot(page, name("add"));
        await page.getByRole("button", { name: "Cancel" }).click();

        await page.getByRole("button", { name: "Replace" }).first().click();
        await expect(page.getByRole("dialog", { name: "Replace GITHUB_TOKEN" })).toBeVisible();
        await shot(page, name("replace"));
        await page.getByRole("button", { name: "Cancel" }).click();

        await page.getByRole("button", { name: "Delete" }).first().click();
        await expect(page.getByRole("dialog", { name: "Delete GITHUB_TOKEN" })).toBeVisible();
        await shot(page, name("delete"));
        await page.getByRole("button", { name: "Cancel" }).click();

        expect(errors).toEqual([]);
      } finally {
        await context.close();
      }
    });
  }
}

test("setup shows the recovery key once, behind an acknowledgement, and the key is gone afterwards", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "setup", "light");

  const pass = page.getByLabel("Master passphrase");
  await expect(pass).toHaveAttribute("type", "password");
  await expect(pass).toHaveAttribute("autocomplete", "off");
  await expect(pass).toHaveAttribute("spellcheck", "false");

  await pass.fill("short");
  await page.getByLabel("Confirm passphrase").fill("short");
  await page.getByRole("button", { name: "Create vault" }).click();
  await expect(page.getByText("Use at least 8 characters.")).toBeVisible();

  await pass.fill(PASSPHRASE);
  await page.getByLabel("Confirm passphrase").fill("something else");
  await page.getByRole("button", { name: "Create vault" }).click();
  await expect(page.getByText("The passphrases do not match.")).toBeVisible();

  await pass.fill(PASSPHRASE);
  await page.getByLabel("Confirm passphrase").fill(PASSPHRASE);
  await page.getByRole("button", { name: "Create vault" }).click();

  await expect(page.getByText("Save your recovery key")).toBeVisible();
  await expect(page.getByText(RECOVERY_KEY)).toBeVisible();
  await expect(page.getByRole("button", { name: "Continue" })).toBeDisabled();
  await page.getByRole("checkbox", { name: "I stored this key somewhere safe" }).click();
  await page.getByRole("button", { name: "Continue" }).click();

  await expect(page.getByText("Unlocked", { exact: true })).toBeVisible();
  await expect(page.locator("body")).not.toContainText(RECOVERY_KEY);
  await expect(page.locator("body")).not.toContainText(PASSPHRASE);
  const stored = await page.evaluate(() => JSON.stringify([{ ...localStorage }, { ...sessionStorage }]));
  expect(stored).not.toContain(RECOVERY_KEY);
  expect(stored).not.toContain(PASSPHRASE);
  expect(errors).toEqual([]);
});

test("locked vault: secret metadata stays listed, every mutation is disabled, unlock by passphrase and by recovery key", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "locked", "light");

  await expect(page.getByText(LOCKED_BANNER)).toBeVisible();
  for (const name of ["OPENAI_API_KEY", "GITHUB_TOKEN", "STAGING_DB_URL"]) await expect(page.getByText(name)).toBeVisible();
  await expect(page.getByText("OTHER_WORKSPACE_TOKEN")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Add secret" })).toBeDisabled();
  for (const label of ["Replace", "Delete"]) {
    const buttons = page.getByRole("button", { name: label, exact: true });
    for (let i = 0; i < (await buttons.count()); i++) await expect(buttons.nth(i)).toBeDisabled();
  }

  await page.getByLabel("Master passphrase").fill("not the passphrase");
  await page.getByRole("button", { name: "Unlock", exact: true }).click();
  await expect(page.getByRole("alert")).toHaveText("Invalid passphrase or recovery key.");
  await expect(page.getByLabel("Master passphrase")).toHaveValue("");
  await expect(page.getByText(LOCKED_BANNER)).toBeVisible();

  await page.getByRole("button", { name: "Use recovery key" }).click();
  await page.getByLabel("Recovery key").fill("PREVIEW-RECOVERY-KEY-0000-1111-2222");
  await page.getByRole("button", { name: "Unlock with recovery key" }).click();
  await expect(page.getByText("Unlocked", { exact: true })).toBeVisible();
  await expect(page.getByText(LOCKED_BANNER)).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Add secret" })).toBeEnabled();

  await page.getByRole("button", { name: "Lock vault" }).click();
  await expect(page.getByText(LOCKED_BANNER)).toBeVisible();
  await expect(page.getByRole("button", { name: "Add secret" })).toBeDisabled();
  await page.getByLabel("Master passphrase").fill(PASSPHRASE);
  await page.getByRole("button", { name: "Unlock", exact: true }).click();
  await expect(page.getByRole("button", { name: "Add secret" })).toBeEnabled();
  expect(errors).toEqual([]);
});

test("secret store is write-only: add, replace and delete clear the value on send and never show it", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "unlocked", "light");

  await expect(page.getByRole("button", { name: /reveal|show|copy/i })).toHaveCount(0);

  // Add: global scope.
  await page.getByRole("button", { name: "Add secret" }).click();
  const value = page.getByLabel("Secret value");
  await expect(value).toHaveAttribute("type", "password");
  await expect(value).toHaveAttribute("autocomplete", "off");
  await expect(page.getByRole("button", { name: /reveal/i })).toHaveCount(0);
  await page.getByLabel("Name").fill("NEW_TOKEN");
  await page.getByLabel("Description (optional)").fill("Added from the spec");
  await value.fill("plaintext-added-1");
  await page.getByRole("button", { name: "Add secret" }).last().click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.getByText("NEW_TOKEN")).toBeVisible();
  await expect(page.getByText("Added from the spec")).toBeVisible();
  await expect(page.locator("body")).not.toContainText("plaintext-added-1");

  // Add: current workspace scope.
  await page.getByRole("button", { name: "Add secret" }).click();
  await page.getByRole("tab", { name: /Workspace/ }).click();
  await page.getByLabel("Name").fill("WS_ONLY");
  await page.getByLabel("Secret value").fill("plaintext-added-2");
  await page.getByRole("button", { name: "Add secret" }).last().click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.locator('[data-part="secret-group-workspace"]').getByText("WS_ONLY")).toBeVisible();

  // Replace: only the value is asked for.
  await page.getByRole("button", { name: "Replace" }).first().click();
  await expect(page.getByLabel("Name")).toHaveCount(0);
  await page.getByLabel("Secret value").fill("plaintext-replaced");
  await page.getByRole("button", { name: "Replace", exact: true }).last().click();
  await expect(page.getByRole("dialog")).toHaveCount(0);

  // A closed dialog keeps nothing: reopening shows an empty value field.
  await page.getByRole("button", { name: "Replace" }).first().click();
  await page.getByLabel("Secret value").fill("typed-then-cancelled");
  await page.getByRole("button", { name: "Cancel" }).click();
  await page.getByRole("button", { name: "Replace" }).first().click();
  await expect(page.getByLabel("Secret value")).toHaveValue("");
  await page.getByRole("button", { name: "Cancel" }).click();

  // Delete asks first.
  await page.getByRole("button", { name: "Delete" }).first().click();
  await expect(page.getByRole("dialog", { name: /Delete/ })).toBeVisible();
  expect((await recorded(page)).deletes).toEqual([]);
  await page.getByRole("button", { name: "Delete secret" }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);

  const sent = await recorded(page);
  expect(sent.puts).toEqual([
    { name: "NEW_TOKEN", scopeKind: "GLOBAL", scopeId: "", valueLength: "plaintext-added-1".length },
    { name: "WS_ONLY", scopeKind: "WORKSPACE", scopeId: "ws-fugue", valueLength: "plaintext-added-2".length },
    { name: "GITHUB_TOKEN", scopeKind: "GLOBAL", scopeId: "", valueLength: "plaintext-replaced".length },
  ]);
  expect(sent.deletes).toHaveLength(1);
  for (const secret of ["plaintext-added-1", "plaintext-added-2", "plaintext-replaced", "typed-then-cancelled"]) {
    await expect(page.locator("body")).not.toContainText(secret);
  }
  const stored = await page.evaluate(() => JSON.stringify([{ ...localStorage }, { ...sessionStorage }]));
  expect(stored).not.toContain("plaintext");
  expect(errors).toEqual([]);
});

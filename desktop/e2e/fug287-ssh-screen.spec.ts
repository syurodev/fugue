import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-287 (SSH-E16): the SSH configurations screen and the shared picker under the strict CSP, against the preview
// host in src/renderer/preview/sshPreview.tsx. Each scene is shot in light and dark.

const KEY_PATH = "/home/dev/.ssh/id_ed25519";
const PASSPHRASE = "correct horse battery staple";
const NEVER_SECRET = "never-stored-pw-1";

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
  saves: { name: string; id: string; auth: string; saveMode: string; scope: string; keyPath: string; secretLength: number; clearSecret: boolean }[];
  provides: { id: string; secretLength: number }[];
  trusts: { id: string; fingerprint: string }[];
  deletes: { id: string; confirm: boolean }[];
  duplicates: string[];
  tests: number;
};
const recorded = (page: Page) => page.evaluate(() => (globalThis as unknown as { __sshPreviewRecorded: Recorded }).__sshPreviewRecorded);
const hold = (page: Page, on: boolean) => page.evaluate((v) => ((globalThis as unknown as { __sshPreview: { hold: boolean } }).__sshPreview.hold = v), on);
const release = (page: Page) => page.evaluate(() => (globalThis as unknown as { __sshPreview: { release(): void } }).__sshPreview.release());

/** Everything the page logs, so a spec can prove no secret reached the console. */
function watchConsole(page: Page): string[] {
  const lines: string[] = [];
  page.on("pageerror", (err) => lines.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => lines.push(`console.${msg.type()}: ${msg.text()}`));
  return lines;
}

async function open(page: Page, scene: "empty" | "list" | "picker", theme: "light" | "dark") {
  await page.goto(`${server.url}/?ssh-preview=1&scene=${scene}&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  if (scene === "picker") await expect(page.locator('[data-part="ssh-picker"]')).toBeVisible();
  else await expect(page.locator('[data-part="ssh-slot"], [data-testid="ssh-empty"]').first()).toBeVisible();
}

async function shot(page: Page, name: string) {
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

/** The form only: the frame has its own labelled hosts and lists. */
const form = (page: Page) => page.locator('[data-part="ssh-form"]');
const select = (page: Page, name: string) => page.locator('[data-part="ssh-row"]', { hasText: name }).click();
const runTest = (page: Page) => page.getByRole("button", { name: /Test connection|Test again/ }).click();

for (const theme of ["light", "dark"] as const) {
  const name = (scene: string) => `ssh-${scene}-${theme}`;

  test(`golden screenshots (${theme}): empty, filled key-file form, import dialog, picker open`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    // The preload bridge of the real app: the dialog answers with a path and nothing else.
    await page.addInitScript((path) => {
      (globalThis as unknown as { fugue: unknown }).fugue = { pickKeyFile: async () => path };
    }, KEY_PATH);
    const logs = watchConsole(page);
    try {
      await open(page, "empty", theme);
      await expect(page.getByText("No SSH configurations yet")).toBeVisible();
      await shot(page, name("empty"));

      // Import from ~/.ssh/config: pick a host, the form fills, nothing is saved.
      await page.getByRole("button", { name: "Import from ~/.ssh/config" }).last().click();
      await expect(page.getByRole("dialog", { name: "Import from ~/.ssh/config" })).toBeVisible();
      await expect(page.locator('[data-part="ssh-import-row"]')).toHaveCount(3);
      await expect(page.getByText("wildcard_host")).toBeVisible();
      await shot(page, name("import-dialog"));
      await page.locator('[data-part="ssh-import-row"][data-alias="prod-db"]').click();
      await expect(form(page).getByLabel("Name", { exact: true })).toHaveValue("prod-db");
      await expect(form(page).getByLabel("Host", { exact: true })).toHaveValue("10.0.4.12");
      await expect(form(page).getByLabel("Port", { exact: true })).toHaveValue("2200");
      expect((await recorded(page)).saves).toHaveLength(0);

      // A new key-file configuration, as the user would fill it.
      await page.getByRole("button", { name: "New", exact: true }).click();
      await form(page).getByLabel("Name", { exact: true }).fill("Staging web");
      await form(page).getByLabel("Host", { exact: true }).fill("staging.example.internal");
      await form(page).getByLabel("User", { exact: true }).fill("deploy");
      await page.getByRole("button", { name: "Choose file…" }).click();
      await expect(form(page).getByLabel("Private key file path", { exact: true })).toHaveText(KEY_PATH);
      // The passphrase is write-only and masked.
      const secret = form(page).getByLabel("Passphrase (optional)", { exact: true });
      await expect(secret).toHaveAttribute("type", "password");
      await expect(secret).toHaveValue("");
      await secret.fill(PASSPHRASE);
      await shot(page, name("form-key-file"));

      await page.getByRole("button", { name: "Save", exact: true }).click();
      await expect(page.locator('[data-part="ssh-row"]', { hasText: "Staging web" })).toBeVisible();
      const saves = (await recorded(page)).saves;
      expect(saves).toHaveLength(1);
      expect(saves[0]).toMatchObject({
        name: "Staging web",
        auth: "KEY_FILE",
        saveMode: "FOREVER",
        scope: "GLOBAL",
        keyPath: KEY_PATH,
        secretLength: PASSPHRASE.length,
      });
      // Cleared after Save, and never filled back in.
      await expect(form(page).getByLabel("Passphrase (optional)", { exact: true })).toHaveValue("");
      await expect(form(page).getByLabel("Passphrase (optional)", { exact: true })).toHaveAttribute("placeholder", /stored/);
      expect(logs.join("\n")).not.toContain(PASSPHRASE);
    } finally {
      await context.close();
    }
  });

  test(`golden screenshots (${theme}): test in progress, passed, unknown host key, changed host key (red), revoked`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 1100 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const logs = watchConsole(page);
    try {
      await open(page, "list", theme);

      // In progress: the checklist shows what ran and what is still to come.
      await select(page, "Staging bastion");
      await hold(page, true);
      await runTest(page);
      await expect(page.locator('[data-part="ssh-step"][data-step="tcp"][data-status="running"]')).toBeVisible();
      await expect(page.locator('[data-part="ssh-step"][data-step="dns"][data-status="ok"]')).toBeVisible();
      await expect(page.locator('[data-part="ssh-step"][data-step="channel"][data-status="pending"]')).toBeVisible();
      await shot(page, name("test-running"));
      await hold(page, false);
      await release(page);
      await expect(page.getByText("The connection works. Every step passed.")).toBeVisible();
      await expect(page.getByText("The key file can be read by other users")).toBeVisible();
      await shot(page, name("test-passed"));

      // An unknown host key: the fingerprint and Trust. Trusting runs the test again.
      await select(page, "Reporting replica");
      await runTest(page);
      const unknown = page.locator('[data-outcome="host_key_unknown"]');
      await expect(unknown).toBeVisible();
      await expect(unknown).toContainText("SHA256:Qm3vT8nJ0b1xYk2uR7sLw9cEaPzD4fHgVtNoXiKyMe0");
      await expect(page.locator('[data-part="ssh-step"][data-step="host_key"][data-status="failed"]')).toBeVisible();
      await shot(page, name("host-key-unknown"));
      await unknown.getByRole("button", { name: "Trust", exact: true }).click();
      await expect(page.getByText("The connection works. Every step passed.")).toBeVisible();
      expect((await recorded(page)).trusts).toEqual([{ id: "cfg-unknown", fingerprint: "SHA256:Qm3vT8nJ0b1xYk2uR7sLw9cEaPzD4fHgVtNoXiKyMe0" }]);

      // A changed host key: red, both fingerprints, Trust new key and Cancel, no "don't ask again".
      await select(page, "Legacy gateway");
      await runTest(page);
      const changed = page.locator('[data-outcome="host_key_changed"]');
      await expect(changed).toBeVisible();
      await expect(changed).toContainText("SHA256:aA1bB2cC3dD4eE5fF6gG7hH8iI9jJ0kK1lL2mM3nN4o");
      await expect(changed).toContainText("SHA256:zZ9yY8xX7wW6vV5uU4tT3sS2rR1qQ0pP9oO8nN7mM6l");
      await expect(changed.getByRole("button", { name: "Trust new key" })).toBeVisible();
      await expect(changed.getByRole("button", { name: "Cancel" })).toBeVisible();
      await expect(page.getByText(/don't ask again|do not ask again/i)).toHaveCount(0);
      expect(
        await changed.evaluate(
          (el) => (globalThis as unknown as { getComputedStyle(e: unknown): { borderTopColor: string } }).getComputedStyle(el).borderTopColor,
        ),
      ).not.toBe("rgba(0, 0, 0, 0)");
      await shot(page, name("host-key-changed"));
      await changed.getByRole("button", { name: "Cancel" }).click();
      await expect(changed).toHaveCount(0);

      // A revoked key is a hard error: it can never be trusted, so there is no button for it.
      await select(page, "Retired host");
      await runTest(page);
      const revoked = page.locator('[data-outcome="host_key_revoked"]');
      await expect(revoked).toBeVisible();
      await expect(revoked).toContainText("can never be trusted");
      await expect(revoked.getByRole("button")).toHaveCount(0);
      await expect(page.getByRole("button", { name: /^Trust/ })).toHaveCount(0);
      await shot(page, name("host-key-revoked"));
      expect(logs.filter((l) => l.startsWith("pageerror"))).toEqual([]);
    } finally {
      await context.close();
    }
  });

  test(`golden screenshots (${theme}): delete lists the users and the hidden count, picker open`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    try {
      await open(page, "list", theme);
      await select(page, "Staging bastion");
      await page.getByRole("button", { name: "Delete", exact: true }).click();
      const dialog = page.getByRole("dialog", { name: "Delete Staging bastion" });
      await dialog.getByRole("button", { name: "Delete configuration" }).click();
      await expect(dialog.getByText("Reporting replica")).toBeVisible();
      await expect(dialog.locator('[data-part="ssh-delete-hidden"]')).toHaveText("2 more in other workspaces");
      await shot(page, name("delete-users"));
      await dialog.getByRole("button", { name: "Delete anyway" }).click();
      await expect(page.locator('[data-part="ssh-row"]', { hasText: "Staging bastion" })).toHaveCount(0);
      expect((await recorded(page)).deletes).toEqual([
        { id: "cfg-bastion", confirm: false },
        { id: "cfg-bastion", confirm: true },
      ]);

      await open(page, "picker", theme);
      await page.getByRole("combobox", { name: "SSH configuration" }).click();
      await expect(page.getByRole("option", { name: /Staging bastion/ })).toBeVisible();
      await expect(page.getByRole("button", { name: "Manage SSH configurations" })).toBeVisible();
      await expect(page.getByRole("button", { name: "Copy user@host:port" })).toBeEnabled();
      await shot(page, name("picker-open"));
    } finally {
      await context.close();
    }
  });
}

test("a save mode Never secret is asked again for every attempt, and is never stored or logged", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 1100 }, deviceScaleFactor: 1 });
  const page = await context.newPage();
  const logs = watchConsole(page);
  try {
    await open(page, "list", "light");
    await select(page, "Vendor VPN host");
    // No secret field in the form: nothing is kept for this mode.
    await expect(page.locator('[data-part="ssh-secret"]')).toHaveCount(0);
    await runTest(page);
    const prompt = page.locator('[data-part="ssh-secret-prompt"]');
    await expect(prompt).toBeVisible();
    await prompt.getByLabel("Password").fill(NEVER_SECRET);
    await prompt.getByRole("button", { name: "Connect" }).click();

    // The host consumed that secret on an attempt that failed before authentication (the server's key changed).
    await expect(page.locator('[data-outcome="host_key_changed"]')).toBeVisible();
    await page.getByRole("button", { name: "Trust new key" }).click();

    // The next attempt has no secret any more, so the screen asks again, with an empty field.
    await expect(prompt).toBeVisible();
    await expect(prompt.getByLabel("Password")).toHaveValue("");
    await prompt.getByLabel("Password").fill(NEVER_SECRET);
    await prompt.getByRole("button", { name: "Connect" }).click();
    await expect(page.getByText("The connection works. Every step passed.")).toBeVisible();

    const rec = await recorded(page);
    expect(rec.provides).toEqual([
      { id: "cfg-never", secretLength: NEVER_SECRET.length },
      { id: "cfg-never", secretLength: NEVER_SECRET.length },
    ]);
    expect(rec.saves).toHaveLength(0);
    expect(logs.join("\n")).not.toContain(NEVER_SECRET);
  } finally {
    await context.close();
  }
});

test("Duplicate selects the copy, which has no secret", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
  const page = await context.newPage();
  try {
    await open(page, "list", "light");
    await select(page, "Staging bastion");
    await page.getByRole("button", { name: "Duplicate" }).click();
    await expect(page.getByRole("heading", { name: "Staging bastion (copy)" })).toBeVisible();
    await expect(form(page).getByLabel("Passphrase (optional)", { exact: true })).toHaveAttribute("placeholder", /Leave empty/);
    expect((await recorded(page)).duplicates).toEqual(["cfg-bastion"]);
  } finally {
    await context.close();
  }
});

test("invalid fields are refused before the host is asked, and a taken name is reported on the name", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
  const page = await context.newPage();
  try {
    await open(page, "list", "light");
    await page.getByRole("button", { name: "New", exact: true }).click();
    await form(page).getByLabel("Name", { exact: true }).fill("Staging bastion");
    await form(page).getByLabel("Host", { exact: true }).fill("-oProxyCommand=x");
    await form(page).getByLabel("User", { exact: true }).fill("deploy");
    await form(page).getByLabel("Private key file", { exact: true }).fill("~/.ssh/id_ed25519");
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await expect(page.getByText("A host cannot start with a dash.")).toBeVisible();
    expect((await recorded(page)).saves).toHaveLength(0);
    await form(page).getByLabel("Host", { exact: true }).fill("ok.example.internal");
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await expect(page.getByText("Another configuration in this scope already uses that name.")).toBeVisible();
  } finally {
    await context.close();
  }
});

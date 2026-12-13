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
const unlock = (page: Page) => page.evaluate(() => (globalThis as unknown as { __sshPreview: { unlock(): void } }).__sshPreview.unlock());
const hold = (page: Page, on: boolean) => page.evaluate((v) => ((globalThis as unknown as { __sshPreview: { hold: boolean } }).__sshPreview.hold = v), on);
const release = (page: Page) => page.evaluate(() => (globalThis as unknown as { __sshPreview: { release(): void } }).__sshPreview.release());

/** Everything the page logs, so a spec can prove no secret reached the console. */
function watchConsole(page: Page): string[] {
  const lines: string[] = [];
  page.on("pageerror", (err) => lines.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => lines.push(`console.${msg.type()}: ${msg.text()}`));
  return lines;
}

async function open(page: Page, scene: "empty" | "list" | "picker" | "locked", theme: "light" | "dark") {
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
      await page.getByRole("button", { name: "New configuration" }).click();
      await form(page).getByLabel("Name", { exact: true }).fill("Staging web");
      await form(page).getByLabel("Host", { exact: true }).fill("staging.example.internal");
      await form(page).getByLabel("User", { exact: true }).fill("deploy");
      await page.getByRole("button", { name: "Choose file…" }).click();
      // The path stays typeable as well as chosen: a plain text field with a Choose file button beside it.
      await expect(form(page).getByLabel("Private key file", { exact: true })).toHaveValue(KEY_PATH);
      await expect(form(page).getByLabel("Private key file", { exact: true })).not.toHaveAttribute("readonly");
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
      await expect(dialog.getByRole("heading", { name: "Used by" })).toBeVisible();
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

  test(`golden screenshots (${theme}): jump host trust and secrets go by hop, locked vault`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 1100 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const logs = watchConsole(page);
    try {
      await open(page, "list", theme);
      await select(page, "Internal database host");

      // The checklist is built from the jump: the jump host's steps first, then the target behind it.
      await hold(page, true);
      await runTest(page);
      await expect(page.locator('[data-part="ssh-step"][data-hop="jump"][data-step="auth"][data-status="pending"]')).toBeVisible();
      await expect(page.locator('[data-part="ssh-step"][data-hop="target"][data-step="jump"][data-status="pending"]')).toBeVisible();
      await expect(page.locator('[data-part="ssh-step"][data-hop="target"][data-step="dns"]')).toHaveCount(0);
      await hold(page, false);
      await release(page);

      // The jump host's key is new: it is trusted for the jump configuration.
      const unknown = page.locator('[data-outcome="host_key_unknown"]');
      await expect(unknown).toContainText("(jump host)");
      await expect(page.locator('[data-part="ssh-step"][data-hop="jump"][data-step="host_key"][data-status="failed"]')).toBeVisible();
      await unknown.getByRole("button", { name: "Trust", exact: true }).click();
      expect((await recorded(page)).trusts).toEqual([{ id: "cfg-jump", fingerprint: "SHA256:jUmPjUmPjUmPjUmPjUmPjUmPjUmPjUmPjUmPjUmP000" }]);

      // Then the jump host wants its password, and so does the host behind it: both are asked for at once.
      const prompt = page.locator('[data-part="ssh-secret-prompt"]');
      await expect(prompt).toBeVisible();
      await expect(prompt.getByLabel("Jump host password")).toBeVisible();
      await expect(prompt.getByLabel("Password", { exact: true })).toBeVisible();
      await shot(page, name("jump-secrets"));
      await prompt.getByLabel("Jump host password").fill("jump-pw-1");
      await prompt.getByLabel("Password", { exact: true }).fill("target-pw-1");
      await prompt.getByRole("button", { name: "Connect" }).click();
      await expect(page.getByText("The connection works. Every step passed.")).toBeVisible();
      expect((await recorded(page)).provides).toEqual([
        { id: "cfg-jump", secretLength: "jump-pw-1".length },
        { id: "cfg-inner", secretLength: "target-pw-1".length },
      ]);
      expect(logs.join("\n")).not.toContain("jump-pw-1");
      expect(logs.join("\n")).not.toContain("target-pw-1");

      // A locked vault: names only, the form is read-only and blank; unlocking shows the real details.
      await open(page, "locked", theme);
      await expect(page.getByText("The vault is locked, so only names are shown")).toBeVisible();
      await expect(page.locator('[data-part="ssh-row"]')).toHaveCount(8);
      await expect(page.locator('[data-part="ssh-row"]').first()).not.toContainText("@");
      await select(page, "Staging bastion");
      await expect(form(page).getByLabel("Host", { exact: true })).toHaveValue("");
      await expect(form(page).getByLabel("Host", { exact: true })).toBeDisabled();
      await expect(page.getByRole("button", { name: "Save", exact: true })).toBeDisabled();
      await shot(page, name("locked"));
      await unlock(page);
      await expect(form(page).getByLabel("Host", { exact: true })).toHaveValue("bastion.example.internal");
      await expect(form(page).getByLabel("Host", { exact: true })).toBeEnabled();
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
    await page.getByRole("button", { name: "New configuration" }).click();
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

test("switching the authentication removes the stored secret instead of reusing it", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
  const page = await context.newPage();
  try {
    await open(page, "list", "light");
    await select(page, "Staging bastion");
    // Key file with a stored passphrase: a password must not inherit it.
    await page.getByRole("button", { name: "Password", exact: true }).click();
    await expect(page.locator('[data-part="ssh-secret-notice"]')).toHaveText("The stored secret is removed when you save.");
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await expect(page.locator('[data-part="ssh-secret-notice"]')).toHaveCount(0);
    const save = (await recorded(page)).saves[0];
    expect(save).toMatchObject({ auth: "PASSWORD", clearSecret: true, secretLength: 0 });
    // And back: the stored secret is gone, so there is nothing to inherit the other way.
    await expect(page.getByLabel("Password", { exact: true })).toHaveAttribute("placeholder", /Enter the password/);
  } finally {
    await context.close();
  }
});

test("changing the save mode of a stored secret says to type it again", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
  const page = await context.newPage();
  try {
    await open(page, "list", "light");
    await select(page, "Staging bastion");
    await form(page).getByRole("combobox", { name: "Remember the passphrase" }).click();
    await page.getByRole("option", { name: "Until restart" }).click();
    await expect(page.locator('[data-part="ssh-secret-notice"]')).toHaveText("Type the secret again, or it is removed when you save.");
    // Going back to the saved mode lifts it.
    await form(page).getByRole("combobox", { name: "Remember the passphrase" }).click();
    await page.getByRole("option", { name: "Forever" }).click();
    await expect(page.locator('[data-part="ssh-secret-notice"]')).toHaveCount(0);
  } finally {
    await context.close();
  }
});

test("leaving a form with unsaved changes asks first, and Enter saves", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
  const page = await context.newPage();
  try {
    await open(page, "list", "light");
    await select(page, "Staging bastion");
    await form(page).getByLabel("User", { exact: true }).fill("someone-else");
    await select(page, "Legacy gateway");
    const dialog = page.getByRole("dialog", { name: "Discard your changes?" });
    await expect(dialog).toBeVisible();
    await dialog.getByRole("button", { name: "Keep editing" }).click();
    await expect(form(page).getByLabel("User", { exact: true })).toHaveValue("someone-else");
    // Enter in a field saves, through the Save button that names this form.
    await form(page).getByLabel("User", { exact: true }).press("Enter");
    await expect.poll(async () => (await recorded(page)).saves.length).toBe(1);
    // Saved, so leaving asks nothing.
    await select(page, "Legacy gateway");
    await expect(form(page).getByLabel("Host", { exact: true })).toHaveValue("changed.example.internal");
    // An untouched new form asks nothing either.
    await page.getByRole("button", { name: "New configuration" }).click();
    await select(page, "Legacy gateway");
    await expect(dialog).toHaveCount(0);
    // But a changed one does, and Discard goes on.
    await select(page, "Staging bastion");
    await form(page).getByLabel("Name", { exact: true }).fill("Edited");
    await select(page, "Legacy gateway");
    await page.getByRole("dialog", { name: "Discard your changes?" }).getByRole("button", { name: "Discard changes" }).click();
    await expect(form(page).getByLabel("Name", { exact: true })).toHaveValue("Legacy gateway");
  } finally {
    await context.close();
  }
});

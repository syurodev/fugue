import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-307 (UIA-E08, UIA-E13, UIA-E15): an agent opens the Database connection form and fills it, against the preview host in
// src/renderer/preview/databasePreview.tsx (scene `agent`). A request reaches the window over the same `ui:<workspace_id>` topic the host
// uses. Each scene is shot in light and dark.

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

type Recorded = { saves: { id: string; name: string; host: string; sshConfigId: string; sslMode: string; passwordLength: number; clearPassword: boolean }[] };
type Request = {
  kind: "open" | "prefill";
  screen: string;
  item_id?: string;
  draft?: Record<string, string>;
  session_label?: string;
  session_id?: string;
  request_id?: string;
};

const recorded = (page: Page) => page.evaluate(() => (globalThis as unknown as { __databasePreviewRecorded: Recorded }).__databasePreviewRecorded);
const agent = (page: Page, request: Request) =>
  page.evaluate((r) => (globalThis as unknown as { __databasePreview: { agent(r: unknown): void } }).__databasePreview.agent(r), request);

async function open(page: Page, theme: "light" | "dark") {
  await page.goto(`${server.url}/?database-preview=1&scene=agent&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.getByText("Empty slot").first()).toBeVisible();
}

async function shot(page: Page, name: string) {
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

const form = (page: Page) => page.locator('[data-part="db-form"]');
/** A field by its label; an agent-filled one also names its marker in the label, so the match allows that suffix. */
const field = (page: Page, label: string) => form(page).getByLabel(new RegExp(`^${label}\\s*(Agent draft.*)?$`));
const banner = (page: Page) => page.locator('[data-part="agent-banner"]');
const fieldMarkers = (page: Page) => page.locator('[data-part="agent-marker"][data-field]:not([data-field^="tab-"])');
const marker = (page: Page, name: string) => page.locator(`[data-part="agent-marker"][data-field="${name}"]`);

/** Sends a request until the window has taken it: the topic subscription is made a moment after the page loads. */
async function deliver(page: Page, request: Request, until: () => Promise<void>) {
  await expect(async () => {
    await agent(page, { ...request, request_id: `req-${Math.random().toString(36).slice(2)}` });
    await until();
  }).toPass({ timeout: 10_000 });
}

const PREFILL: Request = {
  kind: "prefill",
  screen: "database.connection",
  session_label: "Claude #2",
  draft: {
    name: "Orders replica",
    engine: "mysql",
    host: "replica.example.internal",
    database: "orders",
    user: "orders_ro",
    auth: "user_password",
    ssh_config: "Staging bastion",
    ssl_mode: "verify-full",
    ca_path: "/etc/ssl/example-ca.pem",
    comment: "Read-only replica",
    save_mode: "UNTIL_RESTART",
    scope: "Workspace",
  },
};

for (const theme of ["light", "dark"] as const) {
  test.describe(`agent drives the Database form (${theme})`, () => {
    test.use({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });

    test("a prefill opens a new connection: markers, banner, the engine switch, no password, nothing saved", async ({ page }) => {
      await open(page, theme);
      await deliver(page, PREFILL, () => expect(form(page)).toBeVisible({ timeout: 500 }));

      await expect(banner(page)).toContainText("An agent session opened this screen");
      await expect(banner(page).locator('[data-part="agent-session-label"]')).toHaveText("Claude #2");
      await expect(field(page, "Name")).toHaveValue("Orders replica");
      await expect(field(page, "Host")).toHaveValue("replica.example.internal");
      await expect(field(page, "User")).toHaveValue("orders_ro");
      await expect(form(page).getByRole("combobox", { name: /^Database/ })).toHaveValue("orders");
      await expect(field(page, "Comment")).toHaveValue("Read-only replica");
      // The engine switch followed the D1d rules: the new driver's default port, because the agent gave none.
      await expect(field(page, "Port")).toHaveValue("3306");
      for (const name of ["name", "engine", "host", "database", "user", "auth", "comment", "save_mode", "scope"])
        await expect(marker(page, name)).toBeVisible();
      await expect(marker(page, "port")).toHaveCount(0);
      // The tab that holds the SSH and SSL values says an agent filled something there.
      await expect(marker(page, "tab-ssh")).toBeVisible();

      // The password stays empty, says what it waits for, and the user's focus is not taken.
      const secret = field(page, "Password");
      await expect(secret).toHaveValue("");
      await expect(secret).toHaveAttribute("placeholder", "Type the password");
      await expect(page.locator('[data-part="agent-secret-note"]')).toContainText("replica.example.internal:3306");
      // The environment label and the colour are the user's: they are not filled, and Save waits for the label.
      await expect(page.locator('[data-part="db-label-hint"]')).toBeVisible();
      await expect(page.getByRole("button", { name: "Save", exact: true })).toBeDisabled();
      expect((await recorded(page)).saves).toEqual([]);
      await shot(page, `agent-db-prefill-${theme}`);

      await page.getByRole("tab", { name: /SSH\/SSL/ }).click();
      for (const name of ["ssh_config", "ssl_mode", "ca_path"]) await expect(marker(page, name)).toBeVisible();
      await expect(page.locator('[data-part="db-ssh-ssl"]').getByText("Staging bastion").first()).toBeVisible();
      await expect(page.getByLabel(/^CA file/)).toHaveValue("/etc/ssl/example-ca.pem");
      await shot(page, `agent-db-prefill-ssl-${theme}`);

      // Editing a field takes it over: its marker goes, the others stay.
      await page.getByRole("tab", { name: "General" }).click();
      const before = await fieldMarkers(page).count();
      await field(page, "Host").fill("replica2.example.internal");
      await expect(marker(page, "host")).toHaveCount(0);
      await expect(fieldMarkers(page)).toHaveCount(before - 1);
      expect((await recorded(page)).saves).toEqual([]);

      // Dismiss closes the banner only.
      await banner(page).getByRole("button", { name: "Dismiss" }).click();
      await expect(banner(page)).toHaveCount(0);
      await expect(field(page, "Name")).toHaveValue("Orders replica");
      expect((await recorded(page)).saves).toEqual([]);
    });

    test("an agent edit of a saved connection shows the old and new values, and Save clears the stored password", async ({ page }) => {
      await open(page, theme);
      await deliver(page, { kind: "open", screen: "database.connection", item_id: "db-orders" }, () => expect(form(page)).toBeVisible({ timeout: 500 }));
      await expect(field(page, "Host")).toHaveValue("orders.c9x2.eu-west-1.rds.example.internal");
      await expect(page.locator('[data-part="agent-diff"]')).toHaveCount(0);

      // The same session opened it, so the draft lands without a question.
      await agent(page, {
        kind: "prefill",
        screen: "database.connection",
        session_label: "Claude #2",
        request_id: "req-edit-1",
        draft: { host: "orders-new.example.internal", port: "6432", ssl_mode: "require", ca_path: "/etc/ssl/other-ca.pem", comment: "Moved by the agent" },
      });
      const diff = page.locator('[data-part="agent-diff"]');
      await expect(diff).toBeVisible();
      const rows = diff.locator('[data-part="agent-diff-row"]');
      await expect(rows.locator("xpath=.").evaluateAll((els) => els.map((e) => e.getAttribute("data-field")))).resolves.toEqual([
        "host",
        "port",
        "ssl_mode",
        "ca_path",
        "comment",
      ]);
      const hostRow = diff.locator('[data-part="agent-diff-row"][data-field="host"]');
      await expect(hostRow.locator('[data-part="agent-diff-old"]')).toHaveText("orders.c9x2.eu-west-1.rds.example.internal");
      await expect(hostRow.locator('[data-part="agent-diff-new"]')).toHaveText("orders-new.example.internal");
      await expect(hostRow).toHaveAttribute("data-endpoint", "true");
      await expect(diff.locator('[data-part="agent-diff-row"][data-field="ca_path"]')).toContainText("Trust anchor changed");
      await expect(diff).toContainText("The stored password is removed when you save");
      await expect(diff.locator('[data-part="agent-diff-row"][data-field="comment"]')).not.toHaveAttribute("data-endpoint", "true");
      expect((await recorded(page)).saves).toEqual([]);
      await shot(page, `agent-db-edit-diff-${theme}`);

      await page.getByRole("button", { name: "Save", exact: true }).click();
      await expect.poll(async () => (await recorded(page)).saves.length).toBe(1);
      const [saved] = (await recorded(page)).saves;
      expect(saved).toMatchObject({ id: "db-orders", host: "orders-new.example.internal", passwordLength: 0, clearPassword: true });
      // Saved: the agent's changes are the connection now, so no diff and no markers remain.
      await expect(diff).toHaveCount(0);
      await expect(fieldMarkers(page)).toHaveCount(0);
    });

    test("UIA-T11: the agent only lowers verify_full to require, and Save still clears the stored password", async ({ page }) => {
      await open(page, theme);
      await deliver(page, { kind: "open", screen: "database.connection", item_id: "db-orders" }, () => expect(form(page)).toBeVisible({ timeout: 500 }));
      await agent(page, { kind: "prefill", screen: "database.connection", request_id: "req-ssl-1", draft: { ssl_mode: "require" } });
      const diff = page.locator('[data-part="agent-diff"]');
      await expect(diff.locator('[data-part="agent-diff-row"]')).toHaveCount(1);
      const row = diff.locator('[data-part="agent-diff-row"][data-field="ssl_mode"]');
      await expect(row).toHaveAttribute("data-endpoint", "true");
      await expect(row.locator('[data-part="agent-diff-old"]')).toHaveText("Verify full");
      await expect(row.locator('[data-part="agent-diff-new"]')).toHaveText("Require");
      await expect(diff).toContainText("The stored password is removed when you save");
      await page.getByRole("button", { name: "Save", exact: true }).click();
      await expect.poll(async () => (await recorded(page)).saves.length).toBe(1);
      expect((await recorded(page)).saves[0]).toMatchObject({ id: "db-orders", sslMode: "REQUIRE", passwordLength: 0, clearPassword: true });
    });

    test("a saved connection the user opened is asked about first, with what would change", async ({ page }) => {
      await open(page, theme);
      await deliver(page, { kind: "open", screen: "database.connection", item_id: "db-shop" }, () => expect(form(page)).toBeVisible({ timeout: 500 }));
      // Another session sends a draft for it: the user chooses.
      await agent(page, {
        kind: "prefill",
        screen: "database.connection",
        session_label: "Claude #9",
        session_id: "session-9",
        request_id: "req-ask-1",
        draft: { host: "elsewhere.example.internal" },
      });
      const ask = page.locator('[data-part="agent-replace"]');
      await expect(ask.getByText("Replace with the agent's draft?")).toBeVisible({ timeout: 10_000 });
      await expect(ask.locator('[data-part="agent-diff-row"][data-field="host"]')).toBeVisible();
      await expect(field(page, "Host")).toHaveValue("shop.stg.example.internal");
      expect((await recorded(page)).saves).toEqual([]);
      await shot(page, `agent-db-confirm-${theme}`);
      await ask.getByRole("button", { name: "Replace" }).click();
      await expect(field(page, "Host")).toHaveValue("elsewhere.example.internal");
      await expect(marker(page, "host")).toBeVisible();
      expect((await recorded(page)).saves).toEqual([]);
    });
  });
}

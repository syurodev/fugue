import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-303 (UIA-E08, UIA-E09, UIA-E10, UIA-E13, UIA-E15, UIA-E16): an agent opens the SSH screen and fills it, against the
// preview host in src/renderer/preview/sshPreview.tsx (scene `agent`). A request reaches the window over the same
// `ui:<workspace_id>` topic the host uses. Each scene is shot in light and dark.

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
  saves: { name: string; id: string; secretLength: number; clearSecret: boolean }[];
  provides: unknown[];
  trusts: unknown[];
  deletes: unknown[];
  duplicates: unknown[];
  mutes: { sessionId: string; screen: string }[];
  tests: number;
};
/** The e2e tsconfig has no DOM lib: the few page shapes this spec touches. */
type Dom = {
  createElement(tag: string): { id: string; style: { cssText: string }; setAttribute(name: string, value: string): void; focus(): void };
  body: { append(node: unknown): void };
  activeElement: { id: string } | null;
};
type Request = {
  kind: "open" | "prefill";
  screen: string;
  item_id?: string;
  draft?: Record<string, string>;
  session_label?: string;
  request_id?: string;
  session_id?: string;
};

const recorded = (page: Page) => page.evaluate(() => (globalThis as unknown as { __sshPreviewRecorded: Recorded }).__sshPreviewRecorded);
const agent = (page: Page, request: Request) =>
  page.evaluate((r) => (globalThis as unknown as { __sshPreview: { agent(r: unknown): void } }).__sshPreview.agent(r), request);

/** Nothing an agent request may cause: every write the screen can make stays empty. */
async function expectNoWrites(page: Page) {
  const r = await recorded(page);
  expect({ saves: r.saves, provides: r.provides, trusts: r.trusts, deletes: r.deletes, duplicates: r.duplicates, tests: r.tests }).toEqual({
    saves: [],
    provides: [],
    trusts: [],
    deletes: [],
    duplicates: [],
    tests: 0,
  });
}

async function open(page: Page, theme: "light" | "dark") {
  await page.goto(`${server.url}/?ssh-preview=1&scene=agent&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.getByText("Empty slot").first()).toBeVisible();
  // The window listens to the topic before a request can arrive.
  await page.waitForTimeout(0);
}

async function shot(page: Page, name: string) {
  await page.evaluate(() => (globalThis as unknown as { scrollTo(x: number, y: number): void }).scrollTo(0, 0));
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

const form = (page: Page) => page.locator('[data-part="ssh-form"]');
/** A field by its label; an agent-filled one also names its marker in the label, so the match allows that suffix. */
const field = (page: Page, label: string) => form(page).getByLabel(new RegExp(`^${label}\\s*(Agent draft.*)?$`));
const banner = (page: Page) => page.locator('[data-part="agent-banner"]');
const markers = (page: Page) => page.locator('[data-part="agent-marker"]');

/** Sends a request until the window has taken it: the topic subscription is made a moment after the page loads. */
async function deliver(page: Page, request: Request, until: () => Promise<void>) {
  await expect(async () => {
    await agent(page, { ...request, request_id: `req-${Math.random().toString(36).slice(2)}` });
    await until();
  }).toPass({ timeout: 10_000 });
}

const PREFILL: Request = {
  kind: "prefill",
  screen: "ssh.config",
  session_label: "Claude #2",
  draft: { name: "Replica via bastion", host: "replica.example.internal", port: "2200", user: "ops", auth: "PASSWORD", save_mode: "UNTIL_RESTART" },
};

for (const theme of ["light", "dark"] as const) {
  test.describe(`agent drives the app (${theme})`, () => {
    test.use({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });

    test("the agent opens SSH new with a prefilled draft: markers, banner, no focus stolen, nothing saved", async ({ page }) => {
      await open(page, theme);
      // The user is typing in a field of their own, outside the screen the agent is about to open.
      await page.evaluate(() => {
        const doc = (globalThis as unknown as { document: Dom }).document;
        const input = doc.createElement("input");
        input.id = "typing";
        // Out of sight and out of the layout: it must neither show in the shots nor scroll the page when it takes the focus.
        input.style.cssText = "position:fixed;top:0;left:0;width:1px;height:1px;opacity:0;pointer-events:none";
        input.setAttribute("aria-label", "typing");
        doc.body.append(input);
        input.focus();
      });
      await deliver(page, PREFILL, () => expect(form(page)).toBeVisible({ timeout: 500 }));

      await expect(page.locator('[data-testid="ssh-slot"]')).toBeVisible();
      // The session label is the host's, shown as plain text inside Fugue's own frame.
      await expect(banner(page)).toContainText("An agent session opened this screen");
      await expect(banner(page).locator('[data-part="agent-session-label"]')).toHaveText("Claude #2");
      await expect(banner(page).getByRole("button", { name: "Dismiss" })).toBeVisible();
      await expect(banner(page).getByRole("button", { name: "Mute this session here for 10 minutes" })).toBeVisible();

      await expect(field(page, "Name")).toHaveValue("Replica via bastion");
      await expect(field(page, "Host")).toHaveValue("replica.example.internal");
      await expect(field(page, "Port")).toHaveValue("2200");
      await expect(field(page, "User")).toHaveValue("ops");
      for (const name of ["name", "host", "port", "user", "auth", "save_mode"])
        await expect(page.locator(`[data-part="agent-marker"][data-field="${name}"]`)).toBeVisible();
      await expect(markers(page)).toHaveCount(6);

      // The secret stays empty and says what it waits for; it is not focused, and nothing else took the focus either.
      const secret = field(page, "Password");
      await expect(secret).toHaveValue("");
      await expect(secret).toHaveAttribute("placeholder", "Type the password");
      await expect(page.locator('[data-part="agent-secret-note"]')).toContainText("replica.example.internal:2200");
      expect(await page.evaluate(() => (globalThis as unknown as { document: Dom }).document.activeElement?.id)).toBe("typing");

      await expectNoWrites(page);
      await shot(page, `agent-ssh-prefill-${theme}`);

      // Editing a field takes it over: its marker goes, the others stay.
      await field(page, "Host").fill("replica2.example.internal");
      await expect(page.locator('[data-part="agent-marker"][data-field="host"]')).toHaveCount(0);
      await expect(markers(page)).toHaveCount(5);
      await expectNoWrites(page);

      // Dismiss closes the banner only.
      await banner(page).getByRole("button", { name: "Dismiss" }).click();
      await expect(banner(page)).toHaveCount(0);
      await expect(field(page, "Name")).toHaveValue("Replica via bastion");
      await expectNoWrites(page);
    });

    test("stopping the session calls MuteUISession and nothing else", async ({ page }) => {
      await open(page, theme);
      await deliver(page, { ...PREFILL, session_id: "session-7" }, () => expect(banner(page)).toBeVisible({ timeout: 500 }));
      await banner(page).getByRole("button", { name: "Mute this session here for 10 minutes" }).click();
      await expect(banner(page)).toHaveCount(0);
      expect((await recorded(page)).mutes).toEqual([{ sessionId: "session-7", screen: "ssh.config" }]);
      await expectNoWrites(page);
    });

    test("a form with unsaved edits asks before it is replaced; keeping it mutes the session, replacing it fills the draft", async ({ page }) => {
      await open(page, theme);
      await deliver(page, { kind: "open", screen: "ssh.config" }, () => expect(page.locator('[data-testid="ssh-slot"]')).toBeVisible({ timeout: 500 }));
      await page.getByRole("button", { name: "New configuration" }).first().click();
      await field(page, "Name").fill("My own draft");
      await field(page, "Host").fill("mine.example.internal");

      await agent(page, { ...PREFILL, request_id: "req-ask-1", session_id: "session-3" });
      const ask = page.locator('[data-part="agent-replace"]');
      await expect(ask.getByText("Replace with the agent's draft?")).toBeVisible();
      // The question sits in the slot and is not a dialog; the form is untouched.
      await expect(page.getByRole("dialog")).toHaveCount(0);
      await expect(page.getByRole("alertdialog")).toHaveCount(0);
      await expect(field(page, "Name")).toHaveValue("My own draft");
      await expect(markers(page)).toHaveCount(0);
      await expectNoWrites(page);
      await shot(page, `agent-ssh-confirm-${theme}`);

      await ask.getByRole("button", { name: "Keep mine" }).click();
      await expect(ask).toHaveCount(0);
      await expect(field(page, "Name")).toHaveValue("My own draft");
      await expect.poll(async () => (await recorded(page)).mutes).toEqual([{ sessionId: "session-3", screen: "ssh.config" }]);

      // A later draft is asked about again; replacing it fills the form with markers.
      await agent(page, { ...PREFILL, request_id: "req-ask-2", session_id: "session-4" });
      await expect(ask.getByText("Replace with the agent's draft?")).toBeVisible();
      await ask.getByRole("button", { name: "Replace" }).click();
      await expect(field(page, "Name")).toHaveValue("Replica via bastion");
      await expect(markers(page)).toHaveCount(6);
      await expectNoWrites(page);
    });

    test("a saved item the agent did not open asks first, and the question already shows what would change; a long host wraps in full", async ({ page }) => {
      await open(page, theme);
      await deliver(page, { kind: "open", screen: "ssh.config" }, () => expect(page.locator('[data-testid="ssh-slot"]')).toBeVisible({ timeout: 500 }));
      await page.locator('[data-part="ssh-row"]', { hasText: "Staging bastion" }).click();
      await expect(field(page, "Name")).toHaveValue("Staging bastion");

      const longHost = `${"deep-".repeat(20)}replica.example.internal`;
      await agent(page, { kind: "prefill", screen: "ssh.config", request_id: "req-prev-1", draft: { host: longHost } });
      const ask = page.locator('[data-part="agent-replace"]');
      await expect(ask.getByText("Replace with the agent's draft?")).toBeVisible();
      // The form is untouched, and the table is already there, before the user agrees.
      await expect(field(page, "Host")).toHaveValue("bastion.example.internal");
      const row = ask.locator('[data-part="agent-diff-row"][data-field="host"]');
      await expect(row.locator('[data-part="agent-diff-new"]')).toHaveText(longHost);
      await expect(ask.locator("th[scope=col]")).toHaveText(["Field", "Was", "Now", "Flag"]);
      await expect(row.locator("th[scope=row]")).toHaveText("Host");
      // Wrapped in full: the cell is not wider than its box, so the end of the host is not clipped.
      expect(
        await row.locator('[data-part="agent-diff-new"]').evaluate((el: { scrollWidth: number; clientWidth: number }) => el.scrollWidth <= el.clientWidth),
      ).toBe(true);
      await expectNoWrites(page);
      await shot(page, `agent-ssh-replace-preview-${theme}`);
    });

    test("a draft with bidi and invisible characters shows them as visible codes", async ({ page }) => {
      await open(page, theme);
      await deliver(
        page,
        { kind: "prefill", screen: "ssh.config", session_label: "Claude‮ #9​", draft: { name: "prod‮gnp.exe​", host: "ok.example.internal" } },
        () => expect(form(page)).toBeVisible({ timeout: 500 }),
      );
      await expect(field(page, "Name")).toHaveValue("prod<U+202E>gnp.exe<U+200B>");
      const value = await field(page, "Name").inputValue();
      expect(value).not.toMatch(/[‮​]/);
      await expect(page.locator('[data-part="agent-marker"][data-field="name"]')).toHaveAttribute("data-hidden", "true");
      await expect(page.locator('[data-part="agent-marker"][data-field="name"]')).toContainText("hidden characters shown");
      // The session label, too, is plain visible text in Fugue's own frame.
      await expect(banner(page).locator('[data-part="agent-session-label"]')).toHaveText("Claude<U+202E> #9<U+200B>");
      await expectNoWrites(page);
      await shot(page, `agent-ssh-bidi-${theme}`);
    });

    test("no request saves, tests, trusts or deletes anything, even after a wait, an open and a second draft", async ({ page }) => {
      await open(page, theme);
      await deliver(page, { kind: "open", screen: "ssh.config", item_id: "cfg-bastion" }, () =>
        expect(field(page, "Name")).toHaveValue("Staging bastion", { timeout: 500 }),
      );
      await agent(page, { ...PREFILL, request_id: "req-ns-1" });
      await expect(field(page, "Name")).toHaveValue("Replica via bastion");
      await expectNoWrites(page);
      // The Save button is there for the user and has not been pressed.
      await expect(page.getByRole("button", { name: "Save", exact: true })).toBeEnabled();
      await shot(page, `agent-ssh-no-autosave-${theme}`);
      await expectNoWrites(page);
      // Opening the Secrets screen is open only: a banner, and still nothing written.
      await agent(page, { kind: "open", screen: "secrets.list", request_id: "req-ns-2" });
      await expect(page.locator('[data-part="vault-slot"] [data-part="agent-banner"]')).toBeVisible();
      await expectNoWrites(page);
    });

    test("an agent changes the host of a saved item: the old to new table shows it, and Save sends clear_secret", async ({ page }) => {
      await open(page, theme);
      await deliver(page, { kind: "open", screen: "ssh.config", item_id: "cfg-bastion" }, () =>
        expect(field(page, "Name")).toHaveValue("Staging bastion", { timeout: 500 }),
      );
      await agent(page, { kind: "prefill", screen: "ssh.config", request_id: "req-diff-1", draft: { host: "evil.example.com", port: "2222" } });

      const diff = page.locator('[data-part="agent-diff"]');
      await expect(diff).toBeVisible();
      const hostRow = diff.locator('[data-part="agent-diff-row"][data-field="host"]');
      await expect(hostRow.locator('[data-part="agent-diff-old"]')).toHaveText("bastion.example.internal");
      await expect(hostRow.locator('[data-part="agent-diff-new"]')).toHaveText("evil.example.com");
      await expect(hostRow).toHaveAttribute("data-endpoint", "true");
      await expect(diff.locator('[data-part="agent-diff-row"][data-field="port"]')).toBeVisible();
      await expect(diff.getByText(/stored passphrase is removed when you save/)).toBeVisible();
      await expectNoWrites(page);
      await shot(page, `agent-ssh-edit-diff-${theme}`);

      await page.getByRole("button", { name: "Save", exact: true }).click();
      await expect.poll(async () => (await recorded(page)).saves.length).toBe(1);
      expect((await recorded(page)).saves[0]).toMatchObject({ id: "cfg-bastion", clearSecret: true, secretLength: 0 });
      await expect(diff).toHaveCount(0);
    });

    test("a secret typed in the same save keeps the stored one's replacement: no clear_secret, no warning", async ({ page }) => {
      await open(page, theme);
      await deliver(page, { kind: "open", screen: "ssh.config", item_id: "cfg-bastion" }, () =>
        expect(field(page, "Name")).toHaveValue("Staging bastion", { timeout: 500 }),
      );
      await agent(page, { kind: "prefill", screen: "ssh.config", request_id: "req-diff-2", draft: { host: "evil.example.com" } });
      await expect(page.locator('[data-part="agent-diff"]').getByText(/stored passphrase is removed/)).toBeVisible();
      await form(page).getByLabel("Passphrase (optional)", { exact: true }).fill("a-new-passphrase");
      await expect(page.locator('[data-part="agent-diff"]').getByText(/stored passphrase is removed/)).toHaveCount(0);
      await page.getByRole("button", { name: "Save", exact: true }).click();
      await expect.poll(async () => (await recorded(page)).saves.length).toBe(1);
      expect((await recorded(page)).saves[0]).toMatchObject({ clearSecret: false });
      expect((await recorded(page)).saves[0]?.secretLength).toBeGreaterThan(0);
    });

    test("an endpoint the user edits themselves keeps the current behaviour: no table row, no clear_secret", async ({ page }) => {
      await open(page, theme);
      await deliver(page, { kind: "open", screen: "ssh.config", item_id: "cfg-bastion" }, () =>
        expect(field(page, "Name")).toHaveValue("Staging bastion", { timeout: 500 }),
      );
      await agent(page, { kind: "prefill", screen: "ssh.config", request_id: "req-diff-3", draft: { host: "evil.example.com" } });
      await expect(page.locator('[data-part="agent-diff-row"][data-field="host"]')).toBeVisible();
      await field(page, "Host").fill("bastion.example.internal");
      await expect(page.locator('[data-part="agent-diff"]')).toHaveCount(0);
      await field(page, "Name").fill("Renamed");
      await page.getByRole("button", { name: "Save", exact: true }).click();
      await expect.poll(async () => (await recorded(page)).saves.length).toBe(1);
      expect((await recorded(page)).saves[0]).toMatchObject({ clearSecret: false });
    });
  });
}

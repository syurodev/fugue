import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-352 (S1e): the request editor, Send and Cancel, the confirm dialog of a write to prod and the approval dialog of a secret, under the
// strict CSP, against the stateful host in src/renderer/preview/apiPreview.tsx. Each screen is shot in light and dark.

test.describe.configure({ timeout: 120_000 });

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

type Control = { lockVault(): void; holdNextSend(): void; finishHeld(): void };
type Recorded = {
  send: { sends: { path: string; environment: string; method: string; warningToken: string }[]; cancels: string[]; approvals: { variable: string }[] };
};
const recorded = (page: Page) => page.evaluate(() => (globalThis as unknown as { __apiPreviewRecorded: Recorded }).__apiPreviewRecorded.send);
const control = (page: Page, call: keyof Control) =>
  page.evaluate((c) => (globalThis as unknown as { __apiPreview: { send: Control } }).__apiPreview.send[c](), call);

function watchConsole(page: Page): string[] {
  const lines: string[] = [];
  page.on("pageerror", (err) => lines.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => lines.push(`console.${msg.type()}: ${msg.text()}`));
  return lines;
}

const SECRET_SENTINEL = "hunter2-SENTINEL";
const slot = (page: Page) => page.locator('[data-part="slot-container"]').first();
const sidebar = (page: Page) => page.getByRole("complementary", { name: "API client" });
const row = (page: Page, name: string) => sidebar(page).getByRole("treeitem", { name: new RegExp(`(^| )${name}$`) });

async function shot(page: Page, name: string) {
  await page.mouse.move(1270, 890);
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

async function openRequest(page: Page, theme: "light" | "dark", folder: string, name: string, environment?: string) {
  await page.goto(`${server.url}/?api-preview=1&scene=tree&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(sidebar(page)).toBeVisible();
  if (environment) {
    await sidebar(page).getByRole("combobox", { name: "Environment" }).click();
    await page.getByRole("option", { name: new RegExp(`^${environment}(?![-\\w])`) }).click();
  }
  await sidebar(page).getByRole("treeitem", { name: folder, exact: true }).click();
  await row(page, name).click();
  await expect(page.locator('[data-part="api-request"]')).toBeVisible();
}

const send = (page: Page) => page.locator('[data-part="api-url-bar"]').getByRole("button", { name: /^(Send|Cancel)$/ });

for (const theme of ["light", "dark"] as const) {
  test(`golden screenshots (${theme}): the editor with each tab`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const logs = watchConsole(page);
    try {
      await openRequest(page, theme, "users", "Create user");
      await expect(page.locator('[data-part="api-url-bar"] .cm-tpl').first()).toBeVisible();
      await shot(page, `api-request-params-${theme}`);
      for (const [tab, file] of [
        ["Headers", "headers"],
        ["Auth", "auth"],
        ["Body", "body"],
        ["Settings", "settings"],
      ] as const) {
        await page.getByRole("tab", { name: new RegExp(`^${tab}`) }).click();
        if (tab === "Body") await expect(page.getByRole("tabpanel", { name: "Body" }).locator(".cm-editor")).toBeVisible();
        await shot(page, `api-request-${file}-${theme}`);
      }
      await page.getByRole("switch", { name: "Verify the TLS certificate" }).click();
      await expect(page.locator('[data-part="api-tls-banner"]')).toBeVisible();
      await shot(page, `api-request-tls-off-${theme}`);
      expect(logs.join("\n")).not.toContain(SECRET_SENTINEL);
      expect(logs.filter((l) => l.startsWith("pageerror"))).toEqual([]);
    } finally {
      await context.close();
    }
  });

  test(`golden screenshots (${theme}): warn dialog, approval dialog and the errors beside Send`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const logs = watchConsole(page);
    try {
      // A write to prod asks first, and nothing is sent until the user confirms.
      await openRequest(page, theme, "orders", "Create order", "prod");
      await send(page).click();
      const warn = page.getByRole("dialog", { name: "Send this request?" });
      await expect(warn).toBeVisible();
      await expect(warn.getByRole("button", { name: "Cancel" })).toBeFocused();
      expect((await recorded(page)).sends.at(-1)?.warningToken).toBe("");
      await shot(page, `api-warn-dialog-${theme}`);
      await warn.getByRole("button", { name: "Cancel" }).click();
      await expect(warn).toHaveCount(0);
      await expect(send(page)).toBeFocused();

      // A label with control and bidi characters is shown as text, not obeyed.
      await openRequest(page, theme, "orders", "Create order", "prod-eu");
      await send(page).click();
      const hostile = page.getByRole("dialog", { name: "Send this request?" });
      await expect(hostile).toBeVisible();
      await expect(hostile).toContainText("<U+202E>");
      await shot(page, `api-warn-dialog-hidden-chars-${theme}`);
      await hostile.getByRole("button", { name: "Cancel" }).click();
      await openRequest(page, theme, "orders", "Create order", "prod");
      await send(page).click();
      await page.getByRole("dialog", { name: "Send this request?" }).getByRole("button", { name: "Cancel" }).click();

      // The same send after Confirm goes with the token and the response text lands in the placeholder.
      await send(page).click();
      await page.getByRole("dialog", { name: "Send this request?" }).getByRole("button", { name: "Send" }).click();
      await expect(page.locator('[data-part="api-status-line"]')).toContainText("200");
      await shot(page, `api-response-${theme}`);

      // A secret nobody approved for this environment asks first, with Cancel focused.
      await openRequest(page, theme, "users", "Create user");
      await send(page).click();
      const approval = page.getByRole("dialog", { name: "Approve this secret for this environment?" });
      await expect(approval).toBeVisible();
      await expect(approval.getByRole("button", { name: "Cancel" })).toBeFocused();
      await expect(approval).toContainText("api_token");
      await shot(page, `api-approval-dialog-${theme}`);
      await approval.getByRole("button", { name: "Approve" }).click();
      expect((await recorded(page)).approvals.map((a) => a.variable)).toContain("api_token");

      // A variable the environment lacks is named beside Send with a link to the environment editor.
      await openRequest(page, theme, "users", "Update user", "prod");
      await send(page).click();
      const missing = page.locator('[data-part="api-send-notice"]');
      await expect(missing).toContainText("user_id");
      await expect(missing.getByRole("button", { name: "Open the environment editor" })).toBeVisible();
      await shot(page, `api-error-missing-variable-${theme}`);

      // A locked vault names the secret and links to the vault.
      await openRequest(page, theme, "users", "Create user");
      await control(page, "lockVault");
      await send(page).click();
      // The host asks for the approval before it opens the vault, so the vault is only reached after Approve.
      await page.getByRole("dialog", { name: "Approve this secret for this environment?" }).getByRole("button", { name: "Approve" }).click();
      await expect(page.locator('[data-part="api-send-notice"]')).toContainText("api_token");
      await expect(page.locator('[data-part="api-send-notice"]').getByRole("button", { name: "Open the vault to unlock it" })).toBeVisible();
      await shot(page, `api-error-vault-locked-${theme}`);

      expect(logs.join("\n")).not.toContain(SECRET_SENTINEL);
      expect(logs.filter((l) => l.startsWith("pageerror"))).toEqual([]);
    } finally {
      await context.close();
    }
  });
}

test("Send turns into Cancel while an exchange runs, Escape cancels it, and the editor stays editable", async ({ page }) => {
  await openRequest(page, "light", "users", "List users");
  await control(page, "holdNextSend");
  await page.keyboard.press("ControlOrMeta+Enter");
  await expect(send(page)).toHaveText(/Cancel/);
  const url = page.getByRole("textbox", { name: "Request URL" });
  await url.click();
  await page.keyboard.type("/extra");
  await page.keyboard.press("Escape");
  await expect(send(page)).toHaveText(/Send/);
  expect((await recorded(page)).cancels).toHaveLength(1);
});

test("the editor rows start at the slot header's gutter, also when the body scrolls", async ({ page }) => {
  await openRequest(page, "light", "users", "Create user");
  const gutter = async () => {
    const header = await slot(page).locator('[data-part="slot-header"]').boundingBox();
    const bar = await page.locator('[data-part="api-url-bar"]').boundingBox();
    const tabs = await page.getByRole("tablist", { name: "Request parts" }).boundingBox();
    expect(header && bar && tabs).toBeTruthy();
    expect(Math.abs((bar?.x ?? 0) - ((header?.x ?? 0) + 16))).toBeLessThanOrEqual(1);
    expect(Math.abs((tabs?.x ?? 0) - ((header?.x ?? 0) + 16))).toBeLessThanOrEqual(1);
  };
  await gutter();
  await page.getByRole("tab", { name: /^Headers/ }).click();
  const table = await page.locator('[data-part="api-request"] table').first().boundingBox();
  const header = await slot(page).locator('[data-part="slot-header"]').boundingBox();
  expect(Math.abs((table?.x ?? 0) - ((header?.x ?? 0) + 16))).toBeLessThanOrEqual(1);
  await page.setViewportSize({ width: 1280, height: 420 });
  await settle(page);
  await gutter();
});

test.describe("default scrollbars", () => {
  registerReachable("default");
});

test.describe("overlay scrollbars", () => {
  registerReachable("overlay");
});

function registerReachable(scrollbar: string) {
  test(`the last field of a tab is reachable in a 420 px tall window (${scrollbar} scrollbars)`, async ({ page }) => {
    await openRequest(page, "light", "users", "Create user");
    // Overlay scrollbars take no room: a constructed sheet is allowed under the strict CSP, an inline <style> is not.
    if (scrollbar === "overlay") {
      await page.evaluate(`(() => {
        const sheet = new CSSStyleSheet();
        sheet.replaceSync("*{scrollbar-width:none}");
        document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
      })()`);
    }
    await page.setViewportSize({ width: 1280, height: 420 });
    await settle(page);
    await page.getByRole("tab", { name: /^Settings/ }).click();
    const last = page.getByRole("switch", { name: "Verify the TLS certificate" });
    await last.scrollIntoViewIfNeeded();
    const box = await last.boundingBox();
    const area = await slot(page).boundingBox();
    expect(box && area).toBeTruthy();
    expect((box?.y ?? 0) + (box?.height ?? 0)).toBeLessThanOrEqual((area?.y ?? 0) + (area?.height ?? 0) + 1);
    expect(box?.y ?? 0).toBeGreaterThanOrEqual(area?.y ?? 0);
  });
}

test("the variable picker sits on the same line as the credential field it fills", async ({ page }) => {
  await openRequest(page, "light", "users", "Create user");
  await page.getByRole("tab", { name: /^Auth/ }).click();
  if ((await page.getByRole("textbox", { name: "Token" }).count()) === 0) {
    await page.getByRole("combobox", { name: "Type" }).click();
    await page.getByRole("option", { name: /^Bearer/ }).click();
  }
  const field = await page.getByRole("textbox", { name: "Token" }).boundingBox();
  const picker = await page.getByRole("combobox", { name: "Variable for Token" }).boundingBox();
  expect(field && picker).toBeTruthy();
  const centre = (b: { y: number; height: number } | null) => (b?.y ?? 0) + (b?.height ?? 0) / 2;
  expect(Math.abs(centre(field) - centre(picker))).toBeLessThanOrEqual(1);
});

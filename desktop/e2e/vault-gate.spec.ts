import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-166: a locked or not yet created vault shows its own screen before the app frame. The page is the real
// frame (HostFrame) over the in-page preview host, under the strict CSP.

const PASSPHRASE = "preview passphrase 1";
const WRONG = "definitely not it 99";
const RECOVERY_KEY = "PREVIEW-RECOVERY-KEY-0000-1111-2222";

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

type FrameHost = { lockVault(): void };
const host = <T>(page: Page, run: (h: FrameHost) => T) => page.evaluate(`(${run.toString()})(globalThis.__fugueFrameHost)`) as Promise<T>;

function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

async function open(page: Page, vault: "locked" | "not_configured" | "unlocked", mode: "light" | "dark" = "light") {
  await page.setViewportSize({ width: 1280, height: 900 });
  const query = vault === "unlocked" ? "" : `&vault=${vault}`;
  await page.goto(`${server.url}/?app-host=1&theme=${mode}${query}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

const gate = (page: Page) => page.getByTestId("vault-gate");
const sidebar = (page: Page) => page.getByTestId("app-sidebar");
const shot = async (page: Page, name: string) => {
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
};

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => globalThis.localStorage.getItem("fugue-preview-keep") ?? globalThis.localStorage.removeItem("fugue-preview-appstate"));
});

for (const mode of ["light", "dark"] as const) {
  test(`FUG-166 ${mode}: golden screens of the unlock form and the vault setup form`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, "locked", mode);
    await expect(gate(page)).toHaveAttribute("data-screen", "unlock");
    await expect(page.getByText("Unlock your vault")).toBeVisible();
    await expect(page.getByTestId("gate-titlebar")).toBeVisible();
    await expect(page.getByRole("button", { name: "Close window" })).toBeVisible();
    await shot(page, `fug166-vault-unlock-${mode}`);

    await open(page, "not_configured", mode);
    await expect(gate(page)).toHaveAttribute("data-screen", "setup");
    await expect(page.getByText("Create your vault")).toBeVisible();
    await shot(page, `fug166-vault-setup-${mode}`);
    expect(errors).toEqual([]);
  });
}

test("FUG-166: locked, a wrong password is refused and cleared, the right one opens the frame", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "locked");
  // Nothing of the frame, and so nothing of a session, is in the page before the unlock.
  await expect(sidebar(page)).toHaveCount(0);
  await expect(page.getByTestId("app-frame")).toHaveCount(0);

  const field = page.getByLabel("Master passphrase");
  await field.fill(WRONG);
  await page.getByRole("button", { name: "Unlock", exact: true }).click();
  const alert = page.getByRole("alert");
  await expect(alert).toHaveText("Invalid passphrase or recovery key.");
  await expect(alert).not.toContainText(WRONG);
  await expect(field).toHaveValue("");
  await expect(sidebar(page)).toHaveCount(0);

  await field.fill(PASSPHRASE);
  await page.getByRole("button", { name: "Unlock", exact: true }).click();
  await expect(sidebar(page)).toBeVisible();
  await expect(gate(page)).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("FUG-166: not created, the setup shows the recovery key once, then the frame", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "not_configured");
  await expect(sidebar(page)).toHaveCount(0);

  await page.getByLabel("Master passphrase").fill(PASSPHRASE);
  await page.getByLabel("Confirm passphrase").fill(PASSPHRASE);
  await page.getByRole("button", { name: "Create vault" }).click();

  // The vault is unlocked by now, yet the key comes before the frame.
  await expect(page.getByText("Save your recovery key")).toBeVisible();
  await expect(page.getByText(RECOVERY_KEY)).toBeVisible();
  await expect(sidebar(page)).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Continue" })).toBeDisabled();

  await page.getByRole("checkbox", { name: "I stored this key somewhere safe" }).check();
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(sidebar(page)).toBeVisible();
  await expect(page.getByText(RECOVERY_KEY)).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("FUG-166: a lock while the frame is open returns to the unlock screen, and the layout is back after the unlock", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "unlocked");
  await expect(sidebar(page)).toBeVisible();
  await page.locator('[data-part="sidebar-item"]').filter({ hasText: "Claude · desktop" }).click();
  await expect(page.getByText("(session s1)")).toBeVisible();
  await expect.poll(() => page.evaluate(() => globalThis.localStorage.getItem("fugue-preview-appstate") ?? "")).toContain("s1");
  await page.evaluate(() => globalThis.localStorage.setItem("fugue-preview-keep", "1"));

  await host(page, (h) => h.lockVault());
  await expect(gate(page)).toHaveAttribute("data-screen", "unlock");
  await expect(sidebar(page)).toHaveCount(0);
  await expect(page.getByText("(session s1)")).toHaveCount(0);

  await page.getByLabel("Master passphrase").fill(PASSPHRASE);
  await page.getByRole("button", { name: "Unlock", exact: true }).click();
  await expect(sidebar(page)).toBeVisible();
  await expect(page.getByText("(session s1)")).toBeVisible();
  expect(errors).toEqual([]);
});

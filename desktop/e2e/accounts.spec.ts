import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

async function waitForFonts(page: Page) {
  await page.evaluate(async () => {
    const doc = (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document;
    await doc.fonts.ready;
  });
}

interface PreviewTelemetry {
  checkCalls: string[][];
  submitCalls: Array<{ commandId: string; loginId: string }>;
  cancelCalls: string[];
  startCalls: string[];
}

async function readTelemetry(page: Page): Promise<PreviewTelemetry> {
  return page.evaluate(() => (globalThis as unknown as { __accountsPreview: PreviewTelemetry }).__accountsPreview);
}

const SCALES = [
  { label: "100", width: 1280, height: 900, deviceScaleFactor: 1 },
  { label: "125", width: 1024, height: 720, deviceScaleFactor: 1.25 },
] as const;

test.describe("Accounts & Quota (FUG-145: DA-E14, DA-E18, DA-E23)", () => {
  let server: { url: string; close: () => Promise<void> };

  test.beforeAll(async () => {
    if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) {
      throw new Error("out/renderer/index.html missing — run electron-vite build first");
    }
    fs.mkdirSync(SHOTS_DIR, { recursive: true });
    server = await startRendererServer();
  });

  test.afterAll(async () => {
    await server?.close();
  });

  for (const scale of SCALES) {
    for (const theme of ["light", "dark"] as const) {
      test(`screenshots (${theme}, ${scale.label}%): overview, chips, checking+custom-gate, login-code, login-failed`, async ({ browser }) => {
        const context = await browser.newContext({
          viewport: { width: scale.width, height: scale.height },
          deviceScaleFactor: scale.deviceScaleFactor,
        });
        const page = await context.newPage();
        const errors: string[] = [];
        page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
        page.on("console", (msg) => {
          if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
        });

        try {
          // 1. Overview: Signed in + quota bars, Paused + Limit, no quota (agy)
          await page.goto(`${server.url}/?accounts-preview=1&scene=overview&theme=${theme}`, { waitUntil: "networkidle" });
          await waitForFonts(page);
          await expect(page.getByTestId("accounts-list")).toBeVisible();
          await expect(page.getByText("Signed in").first()).toBeVisible();
          await expect(page.getByText(/^Paused · /)).toBeVisible();
          await expect(page.getByText("Limit")).toBeVisible();
          await expect(page.getByText("Quota usage isn't reported by Antigravity.")).toBeVisible();
          await expect(page.locator("body")).not.toContainText("CLI login:");
          const overviewPath = path.join(SHOTS_DIR, `accounts-overview-${theme}-${scale.label}.png`);
          await page.screenshot({ path: overviewPath, fullPage: false });
          expect(fs.statSync(overviewPath).size).toBeGreaterThan(10_000);

          // 2. Chips: Not installed, Couldn't check (timed out + Retry), Needs sign-in + empty quota note
          await page.goto(`${server.url}/?accounts-preview=1&scene=chips&theme=${theme}`, { waitUntil: "networkidle" });
          await waitForFonts(page);
          await expect(page.getByText("Not installed")).toBeVisible();
          await expect(page.getByText("Couldn't check")).toBeVisible();
          await expect(page.getByText("The codex CLI did not answer within 10s. Last known: signed in (5m ago).")).toBeVisible();
          await expect(page.getByText("Needs sign-in")).toBeVisible();
          await expect(page.getByText("No quota reported for this account.")).toHaveCount(0);
          const chipsPath = path.join(SHOTS_DIR, `accounts-chips-${theme}-${scale.label}.png`);
          await page.screenshot({ path: chipsPath, fullPage: false });
          expect(fs.statSync(chipsPath).size).toBeGreaterThan(10_000);

          // 3. Checking… spinner + custom host quota_gate (0.70)
          await page.goto(`${server.url}/?accounts-preview=1&scene=checking&theme=${theme}`, { waitUntil: "networkidle" });
          await waitForFonts(page);
          await expect(page.getByText("Checking…")).toBeVisible();
          await expect(page.locator('[data-window="five_hour"] [data-part="progress"]')).toHaveAttribute("data-secondary", "0.7000");
          const checkingPath = path.join(SHOTS_DIR, `accounts-checking-${theme}-${scale.label}.png`);
          await page.screenshot({ path: checkingPath, fullPage: false });
          expect(fs.statSync(checkingPath).size).toBeGreaterThan(10_000);

          // 4. Login in progress with masked code input + labelled fallback URL button (DA-E18)
          await page.goto(`${server.url}/?accounts-preview=1&scene=login-code&theme=${theme}`, { waitUntil: "networkidle" });
          await waitForFonts(page);
          await expect(page.getByText("Finish in the browser window Claude opened; if the page shows a code, paste it here.")).toBeVisible();
          await expect(page.getByText("No usage yet — appears after the first session")).toBeVisible();
          const linkBtn = page.getByRole("button", { name: "Open sign-in page (shows a code to paste here)" });
          await expect(linkBtn).toHaveCount(1);
          await expect(linkBtn).toHaveAttribute("data-hostname", "claude.ai");
          const loginCodePath = path.join(SHOTS_DIR, `accounts-login-code-${theme}-${scale.label}.png`);
          await page.screenshot({ path: loginCodePath, fullPage: false });
          expect(fs.statSync(loginCodePath).size).toBeGreaterThan(10_000);

          // 5. Failed login + Sign in again (DA-E18)
          await page.goto(`${server.url}/?accounts-preview=1&scene=login-failed&theme=${theme}`, { waitUntil: "networkidle" });
          await waitForFonts(page);
          await expect(page.getByRole("button", { name: "Sign in again" })).toBeVisible();
          await expect(page.getByText("Claude did not accept the login.")).toBeVisible();
          const loginFailedPath = path.join(SHOTS_DIR, `accounts-login-failed-${theme}-${scale.label}.png`);
          await page.screenshot({ path: loginFailedPath, fullPage: false });
          expect(fs.statSync(loginFailedPath).size).toBeGreaterThan(10_000);

          expect(errors).toEqual([]);
        } finally {
          await context.close();
        }
      });
    }
  }

  test("interactive flows: quota tooltip with host quota_gate, auto-check >60s, Refresh & Retry, masked code + DA-E18 command_id reuse", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });

    // 1. Quota tooltip shows local reset + remaining + host-supplied 70% gate only on hover (DA-E14)
    await page.goto(`${server.url}/?accounts-preview=1&scene=checking&theme=light`, { waitUntil: "networkidle" });
    await expect(page.locator("body")).not.toContainText("Teams stop at 70%");
    await page.locator('[data-window="five_hour"]').hover();
    await expect(page.getByText(/Resets \d{2}:\d{2} \(in .+\) · Teams stop at 70%/)).toBeVisible();

    // 2. Stale accounts (>60s) auto-trigger CheckAccounts([]) on pane open; manual Refresh checks all (DA-E23)
    await page.goto(`${server.url}/?accounts-preview=1&scene=stale&theme=light`, { waitUntil: "networkidle" });
    await expect.poll(async () => (await readTelemetry(page)).checkCalls).toEqual([[]]);
    await page.getByRole("button", { name: "Refresh accounts" }).click();
    await expect.poll(async () => (await readTelemetry(page)).checkCalls).toEqual([[], []]);

    // 3. Per-vendor Retry sends CheckAccounts(["codex"]) only; Not installed has no Sign in button (DA-E23)
    await page.goto(`${server.url}/?accounts-preview=1&scene=chips&theme=light`, { waitUntil: "networkidle" });
    const claudeCard = page.locator('[data-part="account-card"][data-vendor="claude"]');
    await expect(claudeCard.getByRole("button", { name: "Sign in" })).toHaveCount(0);
    await page.getByRole("button", { name: "Retry" }).click();
    await expect.poll(async () => (await readTelemetry(page)).checkCalls).toEqual([["codex"]]);

    // 4. DA-E18: masked secret input, transient retry reuses command_id, input clears on accept, code never leaks
    await page.goto(`${server.url}/?accounts-preview=1&scene=login-code&failOnce=1&theme=light`, { waitUntil: "networkidle" });
    const codeInput = page.getByLabel("Login code");
    await expect(codeInput).toHaveAttribute("type", "password");
    await expect(page.getByRole("button", { name: "Reveal secret" })).toHaveCount(0);

    const secretCode = "e2e-oauth-secret#state-1";
    await codeInput.fill(secretCode);
    await page.getByRole("button", { name: "Submit" }).click();
    await expect(page.getByText("Host is unavailable. Check the connection and try again.")).toBeVisible();

    // Retry submit -> must reuse cmd-preview-1 and succeed, clearing the input and showing Code sent.
    await page.getByRole("button", { name: "Submit" }).click();
    await expect(page.getByText("Code sent, waiting for Claude")).toBeVisible();
    await expect(codeInput).toHaveValue("");
    await expect(page.locator("body")).not.toContainText(secretCode);

    const telemetry = await readTelemetry(page);
    expect(telemetry.submitCalls).toEqual([
      { commandId: "cmd-preview-1", loginId: "login-claude-1" },
      { commandId: "cmd-preview-1", loginId: "login-claude-1" },
    ]);

    // Cancel running login calls CancelLogin("claude").
    await page.getByRole("button", { name: "Cancel" }).click();
    await expect.poll(async () => (await readTelemetry(page)).cancelCalls).toEqual(["claude"]);

    // 5. Failed login shows Sign in again and Dismiss works.
    await page.goto(`${server.url}/?accounts-preview=1&scene=login-failed&theme=light`, { waitUntil: "networkidle" });
    await page.getByRole("button", { name: "Dismiss" }).click();
    await expect(page.getByText("Claude did not accept the login.")).toHaveCount(0);

    expect(errors).toEqual([]);
  });
});

test.describe("Accounts & Quota: agy quota (FUG-128)", () => {
  let server: { url: string; close: () => Promise<void> };

  test.beforeAll(async () => {
    if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) {
      throw new Error("out/renderer/index.html missing — run electron-vite build first");
    }
    fs.mkdirSync(SHOTS_DIR, { recursive: true });
    server = await startRendererServer();
  });

  test.afterAll(async () => {
    await server?.close();
  });

  for (const theme of ["light", "dark"] as const) {
    test(`agy card with quota (${theme}): two groups, each with its 7d and 5h limit`, async ({ browser }) => {
      const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
      const page = await context.newPage();
      const errors: string[] = [];
      page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
      page.on("console", (msg) => {
        if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
      });
      try {
        await page.goto(`${server.url}/?accounts-preview=1&scene=agy-quota&theme=${theme}`, { waitUntil: "networkidle" });
        await waitForFonts(page);
        const card = page.locator('[data-part="account-card"][data-vendor="agy"]');
        await expect(card.getByText("Signed in")).toBeVisible();
        await expect(card.locator('[data-part="quota-group-title"]')).toHaveText(["Gemini Models", "Claude and GPT models"]);
        // Each group has the 5h and 7d limits, in the vendor's order, with the vendor's own percentages.
        await expect(card.locator('[data-group="Gemini Models"] [data-part="quota-window-label"]')).toHaveText(["7d", "5h"]);
        await expect(card.locator('[data-group="Claude and GPT models"] [data-part="quota-window-label"]')).toHaveText(["7d", "5h"]);
        await expect(card.locator('[data-window="g1_b2"] [data-part="quota-window-value"]')).toHaveText("72%");
        await expect(card.locator('[data-window="g2_b2"] [data-part="quota-window-value"]')).toHaveText("90%");
        // The same quota rows and the same host gate as the other vendors' cards.
        await expect(card.locator('[data-window="g1_b2"] [data-part="progress"]')).toHaveAttribute("data-secondary", "0.8500");
        await expect(page.locator('[data-part="account-card"][data-vendor="codex"] [data-window="five_hour"] [data-part="progress"]')).toHaveAttribute(
          "data-secondary",
          "0.8500",
        );
        await expect(page.locator("body")).not.toContainText("Quota usage isn't reported");
        const shotPath = path.join(SHOTS_DIR, `accounts-agy-quota-${theme}-100.png`);
        await page.screenshot({ path: shotPath, fullPage: false });
        expect(fs.statSync(shotPath).size).toBeGreaterThan(10_000);
        expect(errors).toEqual([]);
      } finally {
        await context.close();
      }
    });
  }

  for (const theme of ["light", "dark"] as const) {
    test(`agy card says why extra accounts are ignored (${theme}), and other vendors do not (FUG-130)`, async ({ browser }) => {
      const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
      const page = await context.newPage();
      const errors: string[] = [];
      page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
      page.on("console", (msg) => {
        if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
      });
      try {
        await page.goto(`${server.url}/?accounts-preview=1&scene=agy-single-account&theme=${theme}`, { waitUntil: "networkidle" });
        await waitForFonts(page);
        const note = page.locator('[data-part="account-card"][data-vendor="agy"] [data-part="account-extra-accounts-note"]');
        await expect(note).toHaveText(
          "Antigravity keeps one sign-in for this machine, so Fugue uses the account Antigravity is signed in to and ignores extra accounts in your config.",
        );
        await expect(page.locator('[data-part="account-card"][data-vendor="claude"] [data-part="account-extra-accounts-note"]')).toHaveCount(0);
        const shotPath = path.join(SHOTS_DIR, `accounts-agy-single-account-${theme}-100.png`);
        await page.screenshot({ path: shotPath, fullPage: false });
        expect(fs.statSync(shotPath).size).toBeGreaterThan(10_000);
        expect(errors).toEqual([]);
      } finally {
        await context.close();
      }
    });
  }

  test("agy card with an account that has no quota says so instead of drawing empty bars", async ({ page }) => {
    await page.goto(`${server.url}/?accounts-preview=1&scene=agy-no-quota&theme=light`, { waitUntil: "networkidle" });
    await expect(page.getByText("No quota reported for this account.")).toBeVisible();
    await expect(page.locator('[data-part="quota-window-row"]')).toHaveCount(0);
  });

  test("agy quota rows show their reset time and the team gate in the tooltip only", async ({ page }) => {
    await page.goto(`${server.url}/?accounts-preview=1&scene=agy-quota&theme=light`, { waitUntil: "networkidle" });
    await expect(page.locator("body")).not.toContainText("Teams stop at 85%");
    await page.locator('[data-window="g1_b2"]').hover();
    await expect(page.getByText(/Resets \d{2}:\d{2} \(in .+\) · Teams stop at 85%/)).toBeVisible();
  });
});

test.describe("Accounts & Quota: agy sign-in (FUG-129)", () => {
  let server: { url: string; close: () => Promise<void> };

  test.beforeAll(async () => {
    if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) {
      throw new Error("out/renderer/index.html missing — run electron-vite build first");
    }
    fs.mkdirSync(SHOTS_DIR, { recursive: true });
    server = await startRendererServer();
  });

  test.afterAll(async () => {
    await server?.close();
  });

  for (const theme of ["light", "dark"] as const) {
    test(`agy sign-in (${theme}): Google link button, masked code field, machine-wide note`, async ({ browser }) => {
      const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
      const page = await context.newPage();
      const errors: string[] = [];
      page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
      page.on("console", (msg) => {
        if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
      });
      try {
        await page.goto(`${server.url}/?accounts-preview=1&scene=agy-login&theme=${theme}`, { waitUntil: "networkidle" });
        await waitForFonts(page);
        const card = page.locator('[data-part="account-card"][data-vendor="agy"]');
        await expect(card.getByText("Needs sign-in")).toBeVisible();
        await expect(card.getByText("Login running")).toBeVisible();
        await expect(card.getByText(/^Open the Google sign-in link, sign in, then paste the code/)).toBeVisible();
        // The scope note says the sign-in is the computer's, never one per Fugue account.
        await expect(card.locator('[data-part="login-scope-note"]')).toContainText("the whole computer, not one Fugue account");
        const link = card.getByRole("button", { name: "Open Google sign-in page" });
        await expect(link).toHaveCount(1);
        await expect(link).toHaveAttribute("data-hostname", "accounts.google.com");
        await expect(card.getByLabel("Login code")).toHaveAttribute("type", "password");
        await expect(card.getByRole("button", { name: "Cancel" })).toBeVisible();
        const shotPath = path.join(SHOTS_DIR, `accounts-agy-login-${theme}-100.png`);
        await page.screenshot({ path: shotPath, fullPage: false });
        expect(fs.statSync(shotPath).size).toBeGreaterThan(10_000);
        expect(errors).toEqual([]);
      } finally {
        await context.close();
      }
    });
  }

  test("agy sign-in relays the pasted code once with a command id and clears the field", async ({ page }) => {
    await page.goto(`${server.url}/?accounts-preview=1&scene=agy-login&theme=light`, { waitUntil: "networkidle" });
    const card = page.locator('[data-part="account-card"][data-vendor="agy"]');
    const codeInput = card.getByLabel("Login code");
    const secretCode = "agy-e2e-code-4/0Secret";
    await codeInput.fill(secretCode);
    await card.getByRole("button", { name: "Submit" }).click();
    await expect(card.getByText("Code sent, waiting for Antigravity")).toBeVisible();
    await expect(codeInput).toHaveValue("");
    await expect(page.locator("body")).not.toContainText(secretCode);
    expect((await readTelemetry(page)).submitCalls).toEqual([{ commandId: "cmd-preview-1", loginId: "login-agy-1" }]);
  });
});

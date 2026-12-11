import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { CONTENT_SECURITY_POLICY, mimeOf } from "../src/main/appProtocol";

const DESKTOP_DIR = fs.existsSync(path.join(process.cwd(), "out", "renderer")) ? process.cwd() : path.resolve(process.cwd(), "desktop");
const E2E_DIR = path.join(DESKTOP_DIR, "e2e");
const RENDERER_DIR = path.join(DESKTOP_DIR, "out", "renderer");
const SHOTS_DIR = path.join(E2E_DIR, "shots");

function startRendererServer(): Promise<{ url: string; close: () => Promise<void> }> {
  return new Promise((resolve, reject) => {
    const server = http.createServer((req, res) => {
      const reqUrl = new URL(req.url ?? "/", "http://127.0.0.1");
      const relPath = reqUrl.pathname === "/" ? "/index.html" : reqUrl.pathname;
      const target = path.resolve(RENDERER_DIR, `.${relPath}`);
      if (!target.startsWith(RENDERER_DIR + path.sep) || !fs.existsSync(target) || !fs.statSync(target).isFile()) {
        res.writeHead(404);
        res.end("Not found");
        return;
      }
      res.writeHead(200, {
        "Content-Type": mimeOf(target),
        "Content-Security-Policy": CONTENT_SECURITY_POLICY,
      });
      fs.createReadStream(target).pipe(res);
    });
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      if (!addr || typeof addr === "string") {
        reject(new Error("failed to bind server address"));
        return;
      }
      resolve({
        url: `http://127.0.0.1:${addr.port}`,
        close: () => new Promise<void>((done) => server.close(() => done())),
      });
    });
  });
}

async function waitForFonts(page: Page) {
  await page.evaluate(async () => {
    const doc = (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document;
    await doc.fonts.ready;
  });
}

const SCALES = [
  { label: "100", width: 1280, height: 900, deviceScaleFactor: 1 },
  { label: "125", width: 1024, height: 720, deviceScaleFactor: 1.25 },
] as const;

test.describe("Approvals Inbox (FUG-144)", () => {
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
      test(`golden screenshots (${theme}, ${scale.label}%): empty, approvals+relayed+proposal, questions+secret, failed+Retry`, async ({ browser }) => {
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
          // 1. Empty inbox
          await page.goto(`${server.url}/?inbox-preview=1&scene=empty&theme=${theme}`, { waitUntil: "networkidle" });
          await waitForFonts(page);
          await expect(page.getByRole("heading", { name: "No pending approvals" })).toBeVisible();
          const emptyPath = path.join(SHOTS_DIR, `inbox-empty-${theme}-${scale.label}.png`);
          await page.screenshot({ path: emptyPath, fullPage: false });
          expect(fs.statSync(emptyPath).size).toBeGreaterThan(10_000);

          // 2. Approvals + relayed detail + compact team proposal row
          await page.goto(`${server.url}/?inbox-preview=1&scene=approvals&theme=${theme}`, { waitUntil: "networkidle" });
          await waitForFonts(page);
          await expect(page.getByTestId("inbox-list")).toBeVisible();
          await expect(page.getByText("Run database migration against staging replica")).toBeVisible();
          await expect(page.getByText("Execute build verification command")).toBeVisible();
          await expect(page.getByText("Assemble 3-agent team for Gate E1 approvals inbox and verification")).toBeVisible();
          const approvalsPath = path.join(SHOTS_DIR, `inbox-approvals-${theme}-${scale.label}.png`);
          await page.screenshot({ path: approvalsPath, fullPage: false });
          expect(fs.statSync(approvalsPath).size).toBeGreaterThan(10_000);

          // 3. Questions: options & text
          await page.goto(`${server.url}/?inbox-preview=1&scene=questions&theme=${theme}`, { waitUntil: "networkidle" });
          await waitForFonts(page);
          await expect(page.getByTestId("inbox-list")).toBeVisible();
          await expect(page.getByText("Choose rollout strategy for the desktop update")).toBeVisible();
          await expect(page.getByText("Confirm rollback plan before applying schema patch")).toBeVisible();
          const questionsPath = path.join(SHOTS_DIR, `inbox-questions-${theme}-${scale.label}.png`);
          await page.screenshot({ path: questionsPath, fullPage: false });
          expect(fs.statSync(questionsPath).size).toBeGreaterThan(10_000);

          // 4. Secret question (write-only input + Save to Secret Store + From Secret Store tab)
          await page.goto(`${server.url}/?inbox-preview=1&scene=secret&theme=${theme}`, { waitUntil: "networkidle" });
          await waitForFonts(page);
          await expect(page.getByTestId("inbox-list")).toBeVisible();
          await expect(page.getByText("Vendor requests deployment API credential")).toBeVisible();
          await page.getByRole("checkbox", { name: "Save to Secret Store" }).click();
          await expect(page.getByLabel("Secret name")).toBeVisible();
          const secretPath = path.join(SHOTS_DIR, `inbox-secret-${theme}-${scale.label}.png`);
          await page.screenshot({ path: secretPath, fullPage: false });
          expect(fs.statSync(secretPath).size).toBeGreaterThan(10_000);

          // 5. Failed card with Retry + already_answered disappearance & notice
          await page.goto(`${server.url}/?inbox-preview=1&scene=failed&theme=${theme}`, { waitUntil: "networkidle" });
          await waitForFonts(page);
          await expect(page.getByTestId("inbox-list")).toBeVisible();
          await page.getByRole("button", { name: "Allow once" }).first().click();
          await expect(page.getByText("Could not submit response")).toBeVisible();
          await expect(page.getByRole("button", { name: "Retry" })).toBeVisible();
          await page.getByRole("button", { name: "Allow once" }).nth(1).click();
          await expect(page.getByText("This request was already answered elsewhere.")).toBeVisible();
          await expect(page.getByText("Already-answered request in another client")).toHaveCount(0);
          const failedPath = path.join(SHOTS_DIR, `inbox-failed-${theme}-${scale.label}.png`);
          await page.screenshot({ path: failedPath, fullPage: false });
          expect(fs.statSync(failedPath).size).toBeGreaterThan(10_000);

          // 6. Resource RPC error banner (vault.locked public code) + Retry
          await page.goto(`${server.url}/?inbox-preview=1&scene=resource-error&theme=${theme}`, { waitUntil: "networkidle" });
          await waitForFonts(page);
          await expect(page.getByTestId("inbox-list")).toBeVisible();
          await expect(page.getByText("Secret store: Vault is locked. Unlock the vault and retry.")).toBeVisible();
          const resourceErrorPath = path.join(SHOTS_DIR, `inbox-resource-error-${theme}-${scale.label}.png`);
          await page.screenshot({ path: resourceErrorPath, fullPage: false });
          expect(fs.statSync(resourceErrorPath).size).toBeGreaterThan(10_000);

          expect(errors).toEqual([]);
        } finally {
          await context.close();
        }
      });
    }
  }

  test("interactive flows: answer types, secret masking & clearing, Retry, Open session, and slot shortcuts", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });

    // Retry flow on failed card
    await page.goto(`${server.url}/?inbox-preview=1&scene=failed&theme=light`, { waitUntil: "networkidle" });
    await page.getByRole("button", { name: "Allow once" }).first().click();
    await expect(page.getByRole("button", { name: "Retry" })).toBeVisible();
    await page.getByRole("button", { name: "Retry" }).click();
    await expect(page.getByText("Push release tag to origin (triggers transient error for Retry verification)")).toHaveCount(0);

    // Questions + Secret flow
    await page.goto(`${server.url}/?inbox-preview=1&scene=all&theme=light`, { waitUntil: "networkidle" });
    await expect(page.getByRole("listitem")).toHaveCount(6);

    // 1. Answer approval first so questions come into view
    await page.getByRole("button", { name: "Allow once" }).first().click();
    await expect(page.getByRole("listitem")).toHaveCount(5);

    // 2. Answer options question
    await page.getByText("Canary (10%)").click();
    await page.getByRole("button", { name: "Submit answer" }).first().click();
    await expect(page.getByRole("listitem")).toHaveCount(4);

    // 3. Answer text question
    await page.getByPlaceholder("Type your answer…").fill("Verified migration checks");
    await page.getByRole("button", { name: "Submit answer" }).first().click();
    await expect(page.getByRole("listitem")).toHaveCount(3);

    // 4. Answer secret question (masked write-only, no reveal button, saves to store)
    const secretField = page.getByLabel("Secret value");
    await expect(secretField).toHaveAttribute("type", "password");
    await expect(page.getByRole("button", { name: "Reveal secret" })).toHaveCount(0);
    await secretField.fill("super-secret-live-token");
    await page.getByRole("checkbox", { name: "Save to Secret Store" }).click();
    await page.getByLabel("Secret name").fill("DEPLOY_TOKEN");
    await page.getByRole("button", { name: "Submit answer" }).click();
    await expect(page.getByRole("listitem")).toHaveCount(2);
    await expect(page.locator("body")).not.toContainText("super-secret-live-token");

    // 5. Pick saved secret from Secret Store on secret scene
    await page.goto(`${server.url}/?inbox-preview=1&scene=secret&theme=light`, { waitUntil: "networkidle" });
    await page.getByRole("tab", { name: "From Secret Store" }).click();
    await page.getByRole("combobox", { name: "Saved secret" }).click();
    await page.getByRole("option", { name: "OPENAI_API_KEY (Global)" }).click();
    await page.getByRole("button", { name: "Submit answer" }).click();
    await expect(page.getByRole("heading", { name: "No pending approvals" })).toBeVisible();

    // Open session + slot shortcut flow
    await page.goto(`${server.url}/?inbox-preview=1&scene=approvals&theme=light`, { waitUntil: "networkidle" });
    const rows = page.getByRole("listitem");
    await expect(rows).toHaveCount(3);

    // Approve selected first confirm item via slot shortcut (Ctrl+Shift+A)
    await page.keyboard.press("Control+Shift+A");
    await expect(rows).toHaveCount(2);

    // Open session from relayed card opens a session slot alongside inbox
    await page.getByRole("button", { name: "Open session" }).first().click();
    await expect(page.getByTestId("slot-grid").locator('[data-part="slot-container"]')).toHaveCount(2);

    expect(errors).toEqual([]);
  });

  // FUG-178: a Claude permission request relayed by the host, in the Inbox with Allow as an option.
  for (const theme of ["light", "dark"] as const) {
    test(`FUG-178 ${theme}: a relayed Claude approval shows in the Inbox; Allow then Confirm choice answers with the allow option`, async ({ page }) => {
      const errors: string[] = [];
      page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
      page.on("console", (msg) => {
        if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
      });
      await page.setViewportSize({ width: 1280, height: 900 });
      await page.goto(`${server.url}/?inbox-preview=1&scene=relayed-claude&theme=${theme}&preset=1-up`, { waitUntil: "networkidle" });
      await waitForFonts(page);
      await expect(page.getByTestId("inbox-list")).toBeVisible();
      await expect(page.getByText("git push origin main").first()).toBeVisible();
      await expect(page.getByRole("button", { name: "Deny" })).toBeVisible();
      const file = path.join(SHOTS_DIR, `fug178-relayed-inbox-${theme}.png`);
      await page.screenshot({ path: file });
      expect(fs.statSync(file).size).toBeGreaterThan(10_000);
      await page.getByRole("radio", { name: /Allow/ }).check({ force: true });
      await page.getByRole("button", { name: "Confirm choice" }).click();
      await expect(page.getByRole("listitem")).toHaveCount(0);
      const recorded = await page.evaluate(() => (globalThis as unknown as { __inboxPreviewRecorded?: unknown[] }).__inboxPreviewRecorded);
      expect(recorded).toEqual([{ requestId: "req-claude-relay-1", outcome: "answered", optionId: "allow", text: "" }]);
      expect(errors).toEqual([]);
    });
  }

  // FUG-263: mod+shift+a / mod+shift+x answer the selected request with the same payload as its buttons.
  test("FUG-263: the approve and deny shortcuts answer only the selected request, a relayed one with its allow option", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(`${server.url}/?inbox-preview=1&scene=native-and-relayed&theme=light&preset=1-up`, { waitUntil: "networkidle" });
    await waitForFonts(page);
    const recorded = () => page.evaluate(() => (globalThis as unknown as { __inboxPreviewRecorded?: unknown[] }).__inboxPreviewRecorded);
    const rows = page.getByTestId("inbox-list").locator('[data-part="inbox-row"]');
    await expect(rows).toHaveCount(2);
    await rows.nth(1).click({ position: { x: 8, y: 8 } });
    await expect(rows.nth(1)).toHaveAttribute("aria-current", "true");
    await expect(rows.nth(0)).not.toHaveAttribute("aria-current", "true");
    await page.keyboard.press("Control+Shift+A");
    await expect(rows).toHaveCount(1);
    expect(await recorded()).toEqual([{ requestId: "req-claude-relay-1", outcome: "answered", optionId: "allow", text: "" }]);
    // The native request is now selected: approve answers it with allowed_once.
    await page.keyboard.press("Control+Shift+A");
    await expect(rows).toHaveCount(0);
    expect(await recorded()).toEqual([
      { requestId: "req-claude-relay-1", outcome: "answered", optionId: "allow", text: "" },
      { requestId: "req-appr-1", outcome: "allowed_once", optionId: "", text: "" },
    ]);
    expect(errors).toEqual([]);
  });

  test("FUG-263: the deny shortcut denies the selected relayed request", async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(`${server.url}/?inbox-preview=1&scene=relayed-claude&theme=light&preset=1-up`, { waitUntil: "networkidle" });
    await waitForFonts(page);
    await expect(page.getByRole("button", { name: "Deny" })).toBeVisible();
    await page.keyboard.press("Control+Shift+X");
    await expect(page.getByRole("listitem")).toHaveCount(0);
    const recorded = await page.evaluate(() => (globalThis as unknown as { __inboxPreviewRecorded?: unknown[] }).__inboxPreviewRecorded);
    expect(recorded).toEqual([{ requestId: "req-claude-relay-1", outcome: "denied", optionId: "", text: "" }]);
  });
});

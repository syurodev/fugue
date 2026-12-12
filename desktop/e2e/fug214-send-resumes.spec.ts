import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-214: Send resumes a stopped session and a quiet stop shows no banner; only a real error shows one.
// Against the in-page preview host, with golden shots in light and dark.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

const PROMPT = "Message Fugue, / for commands";

function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    // The refused Send of the `failed` scenario is a rejected RPC the host logs; it is the point of that test.
    if (msg.type() === "error" && !/Failed to load resource/.test(msg.text())) errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

async function open(page: Page, kind: string, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?session-preview=stopped-${kind}&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await expect(page.getByPlaceholder(PROMPT)).toBeVisible();
}

const shot = async (page: Page, name: string) => {
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
};

for (const mode of ["light", "dark"] as const) {
  test(`FUG-214 ${mode}: a quiet stop has no banner, a hint, an enabled composer and a header Resume`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, "quiet", mode);
    await expect(page.getByTestId("stopped-session-banner")).toHaveCount(0);
    await expect(page.getByTestId("stopped-composer-hint")).toHaveText("Paused · sending resumes this session");
    await expect(page.getByTestId("header-resume-btn")).toBeVisible();
    const input = page.getByPlaceholder(PROMPT);
    await expect(input).toBeEnabled();
    await input.fill("Now add a regression test.");
    await expect(page.getByRole("button", { name: "Send prompt" })).toBeEnabled();
    await shot(page, `fug-214-quiet-stop-${mode}`);
    expect(errors).toEqual([]);
  });

  test(`FUG-214 ${mode}: while Send resumes, the button spins and the message stays in the composer`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, "resuming", mode);
    const input = page.getByPlaceholder(PROMPT);
    await input.fill("Now add a regression test.");
    await page.getByRole("button", { name: "Send prompt" }).click();
    await expect(page.getByTestId("stopped-composer-hint")).toHaveText("Resuming this session…");
    await expect(input).toHaveValue("Now add a regression test.");
    await expect(page.getByTestId("stopped-session-banner")).toHaveCount(0);
    await shot(page, `fug-214-resuming-${mode}`);
    expect(errors).toEqual([]);
  });

  test(`FUG-214 ${mode}: a refused resume shows the error, keeps the text and leaves the session stopped`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, "failed", mode);
    const input = page.getByPlaceholder(PROMPT);
    await input.fill("Now add a regression test.");
    await page.getByRole("button", { name: "Send prompt" }).click();
    await expect(page.getByText("preview host refusal")).toBeVisible();
    await expect(input).toHaveValue("Now add a regression test.");
    await expect(page.getByTestId("stopped-composer-hint")).toHaveText("Paused · sending resumes this session");
    await shot(page, `fug-214-resume-refused-${mode}`);
    expect(errors).toEqual([]);
  });

  test(`FUG-214 ${mode}: a vendor exit with code 1 shows the banner with the code`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, "exit", mode);
    await expect(page.getByTestId("stopped-session-banner")).toBeVisible();
    await expect(page.getByTestId("stopped-session-reason")).toHaveText("Claude exited (code 1).");
    await expect(page.getByTestId("stopped-resume-btn")).toBeVisible();
    await expect(page.getByPlaceholder(PROMPT)).toBeEnabled();
    await shot(page, `fug-214-vendor-exit-code-1-${mode}`);
    expect(errors).toEqual([]);
  });

  test(`FUG-214 ${mode}: a stop that left a turn unknown shows the banner and says the turn may not have finished`, async ({ page }) => {
    const errors = watchErrors(page);
    await open(page, "unknown", mode);
    await expect(page.getByTestId("stopped-session-reason")).toHaveText("The Fugue host stopped this session. The last turn may not have finished.");
    await shot(page, `fug-214-unknown-turn-${mode}`);
    expect(errors).toEqual([]);
  });
}

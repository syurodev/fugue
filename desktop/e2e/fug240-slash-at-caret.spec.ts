import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-240: the slash command menu opens for the word at the caret, after text or another command, and a pick
// replaces only that word. Against the in-page preview host.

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
const unexpected = (errors: string[]) => errors.filter((e) => !/Failed to load resource/.test(e));
const names = (page: Page) => page.getByRole("option").locator("span:first-child").allTextContents();
const active = (page: Page) => page.locator('[role="option"][aria-selected="true"]');
const caret = (page: Page) => page.getByPlaceholder(PROMPT).evaluate((el) => (el as unknown as { selectionStart: number }).selectionStart);

async function open(page: Page, scenario: "transcript" | "draft", mode: string): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?session-preview=${scenario}&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByPlaceholder(PROMPT)).toBeVisible();
  return errors;
}

const shot = async (page: Page, name: string) => {
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
};

for (const mode of ["light", "dark"] as const) {
  test(`FUG-240 ${mode}: a / after text opens the menu, host commands are disabled, Enter replaces only that word and keeps the caret there`, async ({
    page,
  }) => {
    const errors = await open(page, "transcript", mode);
    const input = page.getByPlaceholder(PROMPT);
    const menu = page.getByRole("listbox", { name: "Commands" });
    await input.focus();
    await input.pressSequentially("explain the diff ");
    await expect(menu).toHaveCount(0);
    await input.pressSequentially("/");
    await expect(menu).toBeVisible();
    // Vendor commands list anywhere; the host's own commands are disabled with the reason.
    expect(await names(page)).toEqual(["/compact", "/review", "/swarm", "/init", "/recompile", "/fugue:team", "/fugue:solo", "/fugue:account"]);
    const account = page.getByRole("option", { name: /fugue:account/ });
    await expect(account).toHaveAttribute("aria-disabled", "true");
    await expect(account).toContainText("Only at the start of the prompt");
    await shot(page, `fug-240-slash-mid-prompt-${mode}`);

    await input.pressSequentially("re");
    expect(await names(page)).toEqual(["/review", "/recompile"]);
    await page.keyboard.press("Enter");
    await expect(input).toHaveValue("explain the diff /review ");
    await expect(menu).toHaveCount(0);
    expect(await caret(page)).toBe("explain the diff /review ".length);

    // After another command, and with text after the caret: a pick keeps both sides.
    await input.fill("/code-review fix  this and that");
    await input.press("Home");
    for (let i = 0; i < "/code-review fix ".length; i++) await page.keyboard.press("ArrowRight");
    await input.pressSequentially("/sw");
    await expect(menu).toBeVisible();
    await page.keyboard.press("Tab");
    await expect(input).toHaveValue("/code-review fix /swarm this and that");
    expect(await caret(page)).toBe("/code-review fix /swarm ".length);
    expect(unexpected(errors)).toEqual([]);
  });
}

test("FUG-240: a / inside a word opens nothing, and the caret moves the menu in and out of a /word", async ({ page }) => {
  const errors = await open(page, "transcript", "light");
  const input = page.getByPlaceholder(PROMPT);
  const menu = page.getByRole("listbox", { name: "Commands" });
  await input.focus();
  for (const text of ["see src/", "open https://", "take 1/", "a/b"]) {
    await input.fill("");
    await input.pressSequentially(text);
    await expect(menu).toHaveCount(0);
  }

  // The host command at the very start of the prompt is enabled; the same word later is not.
  await input.fill("");
  await input.pressSequentially("/fugue:acc");
  await expect(active(page)).toContainText("/fugue:account");
  await input.fill("");
  await input.pressSequentially("hi /fugue:acc");
  await expect(page.getByRole("option", { name: /fugue:account/ })).toHaveAttribute("aria-disabled", "true");
  await page.keyboard.press("Enter");
  // Nothing can be picked, so Enter is held back from sending a half command and the prompt is unchanged.
  await expect(input).toHaveValue("hi /fugue:acc");

  // Arrow keys move the caret out of the word (closing the menu) and back into it (opening it).
  await input.fill("/com later");
  await input.press("End");
  await expect(menu).toHaveCount(0);
  for (let i = 0; i < " later".length; i++) await page.keyboard.press("ArrowLeft");
  await expect(menu).toBeVisible();
  expect(await names(page)).toEqual(["/compact", "/recompile"]);
  await page.keyboard.press("ArrowLeft");
  await expect(menu).toBeVisible();
  // With the caret before the slash the word is not being typed, so the menu closes.
  for (let i = 0; i < 3; i++) await page.keyboard.press("ArrowLeft");
  await expect(menu).toHaveCount(0);

  // Escape keeps the menu closed for that word until the text or the word changes.
  await input.fill("note /c");
  await expect(menu).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  await input.pressSequentially("o");
  await expect(menu).toBeVisible();
  expect(unexpected(errors)).toEqual([]);
});

test("FUG-240: a click that puts the caret in a /word opens the menu", async ({ page }) => {
  const errors = await open(page, "transcript", "light");
  const input = page.getByPlaceholder(PROMPT);
  const menu = page.getByRole("listbox", { name: "Commands" });
  await input.fill("/compact now");
  await input.press("End");
  await expect(menu).toHaveCount(0);
  await input.click({ position: { x: 40, y: 20 } });
  await expect(menu).toBeVisible();
  expect(unexpected(errors)).toEqual([]);
});

for (const mode of ["light", "dark"] as const) {
  test(`FUG-240 ${mode}: the draft composer opens the menu mid-prompt and a pick keeps the text around it`, async ({ page }) => {
    const errors = await open(page, "draft", mode);
    const input = page.getByPlaceholder(PROMPT);
    const menu = page.getByRole("listbox", { name: "Commands" });
    await page.evaluate(() =>
      (
        globalThis as unknown as { __fuguePreview: { host: { data: { queryClient: { setQueryData(key: readonly unknown[], data: unknown): void } } } } }
      ).__fuguePreview.host.data.queryClient.setQueryData(["vendors", "commands-seen", "claude", "ws1", "desktop"], {
        revision: 7,
        vendor: [
          { name: "compact", description: "Free up context" },
          { name: "review", description: "" },
          { name: "swarm", description: "" },
        ],
        fugue: [{ name: "fugue:account", available: true }],
      }),
    );
    await input.focus();
    await input.pressSequentially("please /");
    await expect(menu).toBeVisible();
    expect(await names(page)).toEqual(["/compact", "/review", "/swarm", "/fugue:account"]);
    await expect(page.getByRole("option", { name: /fugue:account/ })).toHaveAttribute("aria-disabled", "true");
    await shot(page, `fug-240-slash-mid-prompt-draft-${mode}`);
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(input).toHaveValue("please /review ");
    expect(await caret(page)).toBe("please /review ".length);
    await input.pressSequentially("src/");
    await expect(menu).toHaveCount(0);
    expect(unexpected(errors)).toEqual([]);
  });
}

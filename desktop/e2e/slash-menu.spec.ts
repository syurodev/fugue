import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-159: the composer's slash command menu under the strict CSP, against the in-page preview host.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

interface Preview {
  host: { commandCalls(): number; data: { queryClient: { setQueryData(key: readonly unknown[], data: unknown): void } } };
}
const calls = (page: Page) => page.evaluate(() => (globalThis as unknown as { __fuguePreview: Preview }).__fuguePreview.host.commandCalls());

/** The transcript preview loads an external avatar that the CSP and the sandbox refuse; that is not this menu. */
const unexpected = (errors: string[]) => errors.filter((e) => !/Failed to load resource/.test(e));

const PROMPT = "Message Fugue, / for commands";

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

const names = (page: Page) => page.getByRole("option").locator("span:first-child").allTextContents();
const active = (page: Page) => page.locator('[role="option"][aria-selected="true"]');

const shot = async (page: Page, name: string) => {
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
};

for (const mode of ["light", "dark"] as const) {
  test(`FUG-159 ${mode}: / opens the menu, typing ranks and filters, the keys move and pick, the menu sends nothing`, async ({ page }) => {
    const errors = await open(page, "transcript", mode);
    const input = page.getByPlaceholder(PROMPT);
    // An open session asks the host for nothing until the first `/`.
    expect(await calls(page)).toBe(0);
    await input.focus();
    await input.pressSequentially("/");
    const menu = page.getByRole("listbox", { name: "Commands" });
    await expect(menu).toBeVisible();
    // The vendor's group first, in the vendor's order, then the fugue: group.
    expect(await names(page)).toEqual(["/compact", "/review", "/swarm", "/init", "/recompile", "/fugue:team", "/fugue:solo", "/fugue:account"]);
    await expect(input).toHaveAttribute("role", "combobox");
    await shot(page, `fug-159-slash-menu-${mode}`);

    // Names that start with the text come first, then names that contain it.
    await input.pressSequentially("com");
    expect(await names(page)).toEqual(["/compact", "/recompile"]);
    await page.keyboard.press("End");
    await expect(active(page)).toContainText("/recompile");
    await page.keyboard.press("Home");
    await expect(active(page)).toContainText("/compact");
    await page.keyboard.press("ArrowDown");
    await expect(active(page)).toContainText("/recompile");
    await expect(input).toHaveAttribute("aria-activedescendant", (await active(page).getAttribute("id")) ?? "");
    await page.keyboard.press("Enter");
    // Enter only fills the prompt: the command is the whole prompt, and nothing was sent.
    await expect(input).toHaveValue("/recompile ");
    await expect(menu).toHaveCount(0);

    // Escape closes the menu; the next character opens it again.
    await input.fill("/");
    await expect(menu).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(menu).toHaveCount(0);
    await input.pressSequentially("s");
    await expect(menu).toBeVisible();
    await page.keyboard.press("Tab");
    await expect(input).toHaveValue("/swarm ");

    // A / inside a word opens nothing (FUG-240 opens the menu for a / after whitespace).
    await input.fill("explain src/com");
    await expect(menu).toHaveCount(0);

    // The list is read for the session and kept: opening and closing the menu asks the host again for nothing.
    const reads = await calls(page);
    expect(reads).toBeLessThanOrEqual(2);
    await input.fill("/");
    await expect(menu).toBeVisible();
    await input.fill("");
    await input.fill("/");
    expect(await calls(page)).toBe(reads);
    expect(unexpected(errors)).toEqual([]);
  });

  test(`FUG-159 ${mode}: a fugue: command that is not available is disabled with the host's reason and cannot be picked`, async ({ page }) => {
    const errors = await open(page, "transcript", mode);
    const input = page.getByPlaceholder(PROMPT);
    await input.focus();
    await input.pressSequentially("/fugue:");
    const team = page.getByRole("option", { name: /fugue:team/ });
    await expect(team).toHaveAttribute("aria-disabled", "true");
    await expect(team).toHaveText("/fugue:teamNot available yet");
    await expect(page.getByRole("option", { name: /fugue:account/ })).not.toHaveAttribute("aria-disabled", "true");
    // The highlight starts on the first row that can be picked and the arrows skip disabled rows.
    await expect(active(page)).toContainText("/fugue:account");
    await page.keyboard.press("ArrowUp");
    await expect(active(page)).toContainText("/fugue:account");
    await shot(page, `fug-159-slash-menu-disabled-${mode}`);
    // A disabled row takes a click without acting on it.
    await team.click({ force: true });
    await expect(input).toHaveValue("/fugue:");
    await page.keyboard.press("Enter");
    await expect(input).toHaveValue("/fugue:account ");
    expect(unexpected(errors)).toEqual([]);
  });
}

test("FUG-159: an IME composition neither opens the menu nor moves it", async ({ page }) => {
  const errors = await open(page, "transcript", "light");
  const input = page.getByPlaceholder(PROMPT);
  const menu = page.getByRole("listbox", { name: "Commands" });
  await input.focus();
  await input.evaluate((el) => el.dispatchEvent(new Event("compositionstart", { bubbles: true })));
  await page.keyboard.insertText("/");
  await expect(input).toHaveValue("/");
  await expect(menu).toHaveCount(0);
  await page.keyboard.press("ArrowDown");
  await expect(menu).toHaveCount(0);
  await input.evaluate((el) => el.dispatchEvent(new Event("compositionend", { bubbles: true })));
  await expect(menu).toBeVisible();
  await expect(active(page)).toContainText("/compact");

  // A composition that starts with the menu open hides it, and the arrow keys then move nothing.
  await input.evaluate((el) => el.dispatchEvent(new Event("compositionstart", { bubbles: true })));
  await expect(menu).toHaveCount(0);
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Tab");
  await expect(input).toHaveValue("/");
  await input.evaluate((el) => el.dispatchEvent(new Event("compositionend", { bubbles: true })));
  await expect(active(page)).toContainText("/compact");
  expect(unexpected(errors)).toEqual([]);
});

for (const mode of ["light", "dark"] as const) {
  test(`FUG-159 ${mode}: a draft pane says commands load after the first send until a list was seen for its vendor, workspace and root, then names its source, and never asks the host`, async ({
    page,
  }) => {
    const errors = await open(page, "draft", mode);
    const input = page.getByPlaceholder(PROMPT);
    const menu = page.getByRole("listbox", { name: "Commands" });
    await input.focus();
    await input.pressSequentially("/");
    // No list was seen: the menu says so in one line that is not a row.
    await expect(menu).toBeVisible();
    await expect(menu).toHaveText("Commands load after the first send");
    await expect(page.getByRole("option")).toHaveCount(0);
    await shot(page, `fug-159-slash-menu-draft-nolist-${mode}`);
    // Typing a command by hand still works: the keys stay with the prompt.
    await input.pressSequentially("x");
    await expect(menu).toContainText("Commands load after the first send");
    await expect(input).toHaveValue("/x");
    await input.fill("/");

    // A session of the same (claude, ws1, desktop) read its list earlier.
    await page.evaluate(() =>
      (globalThis as unknown as { __fuguePreview: Preview }).__fuguePreview.host.data.queryClient.setQueryData(
        ["vendors", "commands-seen", "claude", "ws1", "desktop"],
        {
          revision: 7,
          vendor: [
            { name: "compact", description: "Free up context" },
            { name: "review", description: "" },
            { name: "swarm", description: "" },
          ],
          fugue: [{ name: "fugue:account", available: true }],
        },
      ),
    );
    await expect(menu).toBeVisible();
    await expect(menu.locator('[data-part="command-menu-note"]')).toHaveText("from last session");
    expect(await names(page)).toEqual(["/compact", "/review", "/swarm", "/fugue:account"]);
    // The host's own commands need a session, so a draft shows them disabled.
    await expect(page.getByRole("option", { name: /fugue:account/ })).toContainText("Needs a running session");
    await expect(page.getByRole("option", { name: /fugue:account/ })).toHaveAttribute("aria-disabled", "true");
    await shot(page, `fug-159-slash-menu-draft-${mode}`);
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(input).toHaveValue("/review ");
    expect(await calls(page)).toBe(0);
    expect(unexpected(errors)).toEqual([]);
  });
}

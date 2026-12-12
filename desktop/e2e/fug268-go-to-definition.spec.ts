import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-268 (file editor FE-08 to FE-10, §6; FE-E05, FE-E06 in the app): go to definition from the File tab through the
// language server the host runs. The host is the preview host with a language service: its consent and its installed
// servers are `window.__lang`. Golden shots, light and dark: the consent prompt, a definition opened inside the root, a
// read-only file outside it, and no language server.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

const shot = async (page: Page, name: string) => {
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
};

interface Machine {
  gopls: boolean;
  consent(): "ask" | "allow" | "deny";
  asks: { path: string; line: number; character: number }[];
  syncs: { path: string; version: number; closed: boolean; length: number }[];
}
const machine = async <T>(page: Page, run: (m: Machine) => T): Promise<T> => {
  const handle = await page.evaluateHandle(() => (globalThis as unknown as { __lang: Machine }).__lang);
  return handle.evaluate(run);
};

const GUARD_PATH = "internal/git/guard.go";
const STDLIB_PATH = "/usr/local/go/src/strings/strings.go";

async function openGuard(page: Page, mode: "light" | "dark", problems: string[]): Promise<Locator> {
  page.on("pageerror", (err) => problems.push(err.message));
  page.on("console", (msg) => {
    if (msg.type() === "error") problems.push(msg.text());
  });
  await page.setViewportSize({ width: 1400, height: 860 });
  await page.goto(`${server.url}/?session-preview=go-to-definition&theme=${mode}`, { waitUntil: "networkidle" });
  const session = page.locator('[data-testid="slot-preview"]');
  const header = session.getByRole("button", { name: /Worked for/ });
  await header.press("Enter");
  await expect(header).toHaveAttribute("aria-expanded", "true");
  await session.locator('[data-part="tool-row"][data-verb="read"] [data-part="file-badge"]').first().click();
  const slot = page.locator('[data-testid="slot-file"]');
  await expect(slot.locator(`[data-part="file-viewer"][data-path="${GUARD_PATH}"]`)).toBeVisible();
  // The worker's highlight is in: the lines are drawn in token spans.
  await expect(slot.locator('[data-line="11"] [data-slot="code-block-line-content"] span').first()).toBeVisible();
  return slot;
}

/** The centre of `text` on a line of the viewer, in page coordinates: a name is a few characters of a line, not an element. */
async function centreOf(slot: Locator, line: number, text: string): Promise<{ x: number; y: number }> {
  const handle = await slot.locator(`[data-line="${line}"] [data-slot="code-block-line-content"]`).elementHandle();
  if (!handle) throw new Error(`line ${line} is not on the page`);
  return handle.evaluate((content: unknown, needle: string) => {
    // The page's DOM, typed as far as this needs: the spec's TypeScript has no DOM library.
    interface Text {
      textContent: string | null;
    }
    interface Page {
      createTreeWalker(root: unknown, what: number): { nextNode(): Text | null };
      createRange(): {
        setStart(n: Text, o: number): void;
        setEnd(n: Text, o: number): void;
        getBoundingClientRect(): { x: number; y: number; width: number; height: number };
      };
    }
    const doc = (globalThis as unknown as { document: Page }).document;
    const SHOW_TEXT = 4;
    const whole = (content as Text).textContent ?? "";
    const from = whole.indexOf(needle);
    if (from < 0) throw new Error(`${needle} is not on the line`);
    const target = from + Math.floor(needle.length / 2);
    const walker = doc.createTreeWalker(content, SHOW_TEXT);
    let seen = 0;
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const length = node.textContent?.length ?? 0;
      if (target < seen + length) {
        const range = doc.createRange();
        range.setStart(node, target - seen);
        range.setEnd(node, target - seen + 1);
        const box = range.getBoundingClientRect();
        return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
      }
      seen += length;
    }
    throw new Error("no text node");
  }, text);
}

async function ctrlClick(page: Page, slot: Locator, line: number, text: string): Promise<void> {
  const { x, y } = await centreOf(slot, line, text);
  await page.keyboard.down("Control");
  await page.mouse.click(x, y);
  await page.keyboard.up("Control");
}

const current = (slot: Locator, line: number) => slot.locator(`[data-line="${line}"][data-current="true"]`);

for (const mode of ["light", "dark"] as const) {
  test(`FUG-268 ${mode}: consent first, then go to definition inside the root, Back and Forward, and outside it read-only`, async ({ page }) => {
    const problems: string[] = [];
    const slot = await openGuard(page, mode, problems);

    // No consent: the host answers lang.consent_required and the tab asks; nothing was sent to a server (FE-10, FE-E06).
    await ctrlClick(page, slot, 11, "ErrOutside");
    const prompt = slot.getByRole("status").filter({ hasText: "Language servers can run code from this project" });
    await expect(prompt).toBeVisible();
    await expect(prompt.getByRole("button", { name: "Allow" })).toBeVisible();
    await expect(prompt.getByRole("button", { name: "Not now" })).toBeVisible();
    expect(await machine(page, (m) => m.consent())).toBe("ask");
    await shot(page, `fug268-consent-prompt-${mode}`);

    // Not now: the prompt goes and the choice is not stored.
    await prompt.getByRole("button", { name: "Not now" }).click();
    await expect(prompt).toHaveCount(0);
    expect(await machine(page, (m) => m.consent())).toBe("ask");

    // Allow: the consent is stored and the request that asked goes again: it opens the definition in this tab (line 6).
    await ctrlClick(page, slot, 11, "ErrOutside");
    await prompt.getByRole("button", { name: "Allow" }).click();
    await expect(current(slot, 6)).toBeVisible();
    await expect(slot.locator('[data-part="file-tab"]')).toHaveCount(1);
    expect(await machine(page, (m) => m.consent())).toBe("allow");
    // The position went to the host as the language server counts it: zero-based line, UTF-16 character.
    const asks = await machine(page, (m) => m.asks);
    expect(asks.at(-1)).toEqual({ path: GUARD_PATH, line: 10, character: 14 });
    await shot(page, `fug268-definition-inside-${mode}`);

    // Back goes to where the jump started, Forward returns (Alt+Left and Alt+Right on Linux).
    const history = slot.locator('[data-part="definition-history"]');
    await expect(history.getByRole("button", { name: "Back" })).toBeEnabled();
    await expect(history.getByRole("button", { name: "Forward" })).toBeDisabled();
    await page.keyboard.press("Alt+ArrowLeft");
    await expect(current(slot, 11)).toBeVisible();
    await expect(history.getByRole("button", { name: "Forward" })).toBeEnabled();
    await page.keyboard.press("Alt+ArrowRight");
    await expect(current(slot, 6)).toBeVisible();

    // A name in the standard library: outside every root, so it opens read-only in a tab of its own, with its badge and no Edit.
    await page.keyboard.press("Alt+ArrowLeft");
    await ctrlClick(page, slot, 10, "Contains");
    await expect(slot.locator(`[data-part="file-viewer"][data-path="${STDLIB_PATH}"]`)).toBeVisible();
    await expect(slot.locator('[data-part="file-tab"]')).toHaveCount(2);
    await expect(current(slot, 5)).toContainText("func Contains");
    await expect(slot.getByText("Read-only")).toBeVisible();
    await expect(slot.getByRole("button", { name: "Edit" })).toHaveCount(0);
    await shot(page, `fug268-definition-outside-${mode}`);
    // A file outside the root is not asked about again: it has no language server of its own.
    await ctrlClick(page, slot, 5, "Contains");
    expect((await machine(page, (m) => m.asks)).every((a) => a.path === GUARD_PATH)).toBe(true);
    expect(problems).toEqual([]);
  });

  test(`FUG-268 ${mode}: no language server found, then several definitions, F12 in the viewer and in the editor`, async ({ page }) => {
    const problems: string[] = [];
    const slot = await openGuard(page, mode, problems);
    await page.evaluate(() => {
      (globalThis as unknown as { __lang: Machine }).__lang.gopls = false;
    });

    // Not installed: the line names the language and the command to install.
    await ctrlClick(page, slot, 11, "ErrOutside");
    const none = slot.getByRole("status").filter({ hasText: "No language server for Go" });
    await expect(none).toContainText("Install gopls to enable Go to definition.");
    await shot(page, `fug268-no-server-${mode}`);
    expect(await machine(page, (m) => m.consent())).toBe("ask");

    // Installed and allowed: two definitions of `guard` come as a list; choosing one opens it, in the other file's tab.
    await page.evaluate(() => {
      (globalThis as unknown as { __lang: Machine }).__lang.gopls = true;
    });
    await slot.getByRole("button", { name: "Dismiss" }).click();
    await ctrlClick(page, slot, 11, "ErrOutside");
    await slot.getByRole("button", { name: "Allow" }).click();
    await expect(current(slot, 6)).toBeVisible();
    await ctrlClick(page, slot, 9, "guard");
    const choices = slot.locator('[data-part="definition-choices"]');
    await expect(choices).toContainText("2 definitions");
    await choices.getByRole("button", { name: /main\.go/ }).click();
    await expect(slot.locator(`[data-part="file-viewer"][data-path="cmd/fugue/main.go"]`)).toBeVisible();
    await expect(current(slot, 3)).toBeVisible();

    // F12 in the viewer asks about the name the user clicked.
    await page.keyboard.press("Alt+ArrowLeft");
    await expect(slot.locator(`[data-part="file-viewer"][data-path="${GUARD_PATH}"]`)).toBeVisible();
    const click = await centreOf(slot, 11, "ErrOutside");
    await page.mouse.click(click.x, click.y);
    await page.keyboard.press("F12");
    await expect(current(slot, 6)).toBeVisible();

    // In the editor: F12 and Ctrl+click go through CodeMirror, and unsaved text is sent to the server first.
    await slot.getByRole("button", { name: "Edit" }).click();
    const cm = slot.locator(".cm-content");
    await expect(cm).toContainText("func guard(path string) error");
    await cm.click();
    await page.keyboard.press("Control+End");
    await page.keyboard.type("\n// typed");
    await page.keyboard.press("Control+g");
    await slot.locator('[data-part="goto-bar"]').getByRole("textbox", { name: "Go to line" }).fill("11:12");
    await page.keyboard.press("Enter");
    await page.keyboard.press("F12");
    await expect(slot.locator(".cm-activeLine")).toContainText("var ErrOutside");
    const syncs = await machine(page, (m) => m.syncs);
    expect(syncs.at(-1)).toMatchObject({ path: GUARD_PATH, closed: false });
    expect(syncs.at(-1)?.length).toBeGreaterThan(100);
    expect(problems).toEqual([]);
  });
}

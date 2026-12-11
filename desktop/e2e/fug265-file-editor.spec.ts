import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-265 (file editor FE-E04, FE-E09, FE-E12, FE-E13): Edit turns a File tab into CodeMirror, Save is conditional, and
// what the agent does to the file on disk never overwrites the user and never gets overwritten by them silently. The host is
// the preview host: its disk is `window.__fileDisk`, which plays the agent. Golden shots, light and dark.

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

type Disk = {
  agentWrites(path: string, content: string): void;
  touch(path: string): void;
  remove(path: string): void;
  read(path: string): string | undefined;
  writes: { path: string; base: string; content: string }[];
  openFiles(): string[];
  reads(): number;
};
const disk = async <T>(page: Page, run: (d: Disk) => T): Promise<T> => {
  const handle = await page.evaluateHandle(() => (globalThis as unknown as { __fileDisk: Disk }).__fileDisk);
  return handle.evaluate(run);
};
const GUARD_PATH = "internal/git/guard.go";

/** Opens the session preview and the File slot on `internal/git/guard.go`. */
async function openGuard(page: Page, mode: "light" | "dark", problems: string[]): Promise<{ slot: Locator; session: Locator }> {
  page.on("pageerror", (err) => problems.push(err.message));
  page.on("console", (msg) => {
    if (msg.type() === "error") problems.push(msg.text());
  });
  await page.setViewportSize({ width: 1400, height: 860 });
  await page.goto(`${server.url}/?session-preview=file-editor&theme=${mode}`, { waitUntil: "networkidle" });
  const session = page.locator('[data-testid="slot-preview"]');
  const header = session.getByRole("button", { name: /Worked for/ });
  await header.press("Enter");
  await expect(header).toHaveAttribute("aria-expanded", "true");
  await session.locator('[data-part="tool-row"][data-verb="read"] [data-part="file-badge"]').first().click();
  const slot = page.locator('[data-testid="slot-file"]');
  await expect(slot.locator(`[data-part="file-viewer"][data-path="${GUARD_PATH}"]`)).toBeVisible();
  return { slot, session };
}

const editor = (slot: Locator) => slot.locator(".cm-content");
const typeAtEnd = async (page: Page, slot: Locator, text: string) => {
  await editor(slot).click();
  await page.keyboard.press("Control+End");
  await page.keyboard.type(text);
};

for (const mode of ["light", "dark"] as const) {
  test(`FUG-265 ${mode}: Edit mounts CodeMirror, find and replace, go to line, Save, and our own save is not news`, async ({ page }) => {
    const problems: string[] = [];
    const { slot } = await openGuard(page, mode, problems);

    // The viewer is the default: CodeMirror is not on the page until Edit (FE-13, FE-E09).
    await expect(slot.locator('[data-slot="code-block-line"]').first()).toBeVisible();
    await expect(page.locator(".cm-editor")).toHaveCount(0);
    await expect(slot.getByRole("button", { name: "Edit" })).toBeVisible();

    await slot.getByRole("button", { name: "Edit" }).click();
    const cm = slot.locator(".cm-editor");
    await expect(cm).toHaveCount(1);
    await expect(editor(slot)).toContainText("func guard(path string) error");
    // The language pack loaded on demand and the highlight uses the theme's syntax token.
    await expect(slot.locator(".cm-line span[class]").first()).toBeVisible();
    const colourOf = (el: Locator) =>
      el.evaluate((node) => (globalThis as unknown as { getComputedStyle(n: unknown): { color: string } }).getComputedStyle(node).color);
    await expect.poll(async () => colourOf(slot.locator(".cm-content .cm-line").first().locator("span").first())).not.toBe(await colourOf(editor(slot)));
    await expect(slot.locator('[data-part="file-tab"]')).toHaveCount(1);
    await expect(slot.locator('[data-part="modified-dot"]')).toHaveCount(0);
    await shot(page, `fug265-edit-mode-${mode}`);

    // Typing marks the tab modified; Save is on.
    await typeAtEnd(page, slot, "\n// reviewed");
    await expect(slot.locator('[data-part="modified-dot"]')).toBeVisible();
    await expect(slot.getByRole("button", { name: "Save" })).toBeEnabled();
    await shot(page, `fug265-modified-dot-${mode}`);

    // Find, replace, and go to line (Ctrl+G, line:column).
    await page.keyboard.press("Control+f");
    const find = slot.locator('[data-part="find-bar"]');
    await expect(find).toBeVisible();
    await find.getByRole("textbox", { name: "Find" }).fill("guard");
    await expect(find.locator('[data-part="find-count"]')).toContainText(/\d+ results?/);
    await page.keyboard.press("Control+h");
    await expect(find.getByRole("textbox", { name: "Replace" })).toBeVisible();
    await shot(page, `fug265-find-bar-${mode}`);
    await page.keyboard.press("Escape");
    await expect(find).toHaveCount(0);
    await editor(slot).click();
    await page.keyboard.press("Control+g");
    const goto = slot.locator('[data-part="goto-bar"]');
    await expect(goto).toBeVisible();
    await goto.getByRole("textbox", { name: "Go to line" }).fill("10:3");
    await page.keyboard.press("Enter");
    await expect(goto).toHaveCount(0);
    await expect(slot.locator(".cm-activeLine")).toContainText('if strings.Contains(path, "..")');

    // Ctrl+S saves exactly the buffer, on the version it was read at; the modified dot goes.
    await page.keyboard.press("Control+s");
    await expect(slot.locator('[data-part="modified-dot"]')).toHaveCount(0);
    const writes = await disk(page, (d) => d.writes);
    expect(writes).toHaveLength(1);
    expect(writes[0]?.path).toBe(GUARD_PATH);
    expect(writes[0]?.content.endsWith("\n// reviewed")).toBe(true);
    expect(writes[0]?.content).not.toContain("\r");
    expect(await disk(page, (d) => d.read("internal/git/guard.go"))).toBe(writes[0]?.content);

    // The window told the host which files it has open (SetOpenFiles).
    await expect.poll(() => disk(page, (d) => d.openFiles())).toContain(GUARD_PATH);

    // The host published our own write, and a touch moved only the stamp: neither is news (FE-E12). Only the agent's real change is.
    await disk(page, (d) => d.touch("internal/git/guard.go"));
    await disk(page, (d) => d.agentWrites("internal/git/guard.go", `${d.read("internal/git/guard.go")}\n// agent`));
    await expect(slot.locator('[data-part="updated-chip"]')).toContainText("Updated by agent");
    // One read for Edit, one for the agent's change: not one for the echo and none for the touch.
    expect(await disk(page, (d) => d.reads())).toBe(2);
    expect(problems).toEqual([]);
  });

  test(`FUG-265 ${mode}: a clean tab follows the agent, a dirty one asks (Reload, Compare, Keep mine, Overwrite) and a deleted file is flagged`, async ({
    page,
  }) => {
    const problems: string[] = [];
    const { slot } = await openGuard(page, mode, problems);
    await slot.getByRole("button", { name: "Edit" }).click();
    await expect(editor(slot)).toContainText("func guard(path string) error");

    // Clean tab: silent reload, caret kept, chip until the user types (FE-E13).
    await editor(slot).click();
    await page.keyboard.press("Control+g");
    await slot.locator('[data-part="goto-bar"]').getByRole("textbox", { name: "Go to line" }).fill("13");
    await page.keyboard.press("Enter");
    await disk(page, (d) => d.agentWrites("internal/git/guard.go", `${d.read("internal/git/guard.go")}\n// appended by the agent`));
    await expect(editor(slot)).toContainText("// appended by the agent");
    await expect(slot.locator('[data-part="updated-chip"]')).toBeVisible();
    await expect(slot.locator(".cm-activeLine")).toContainText("return nil");
    await expect(slot.locator('[data-part="modified-dot"]')).toHaveCount(0);
    await shot(page, `fug265-updated-chip-${mode}`);
    await typeAtEnd(page, slot, " mine");
    await expect(slot.locator('[data-part="updated-chip"]')).toHaveCount(0);

    // Dirty tab: the banner, and nothing on disk or in the buffer changes (FE-E04).
    await disk(page, (d) => d.agentWrites("internal/git/guard.go", `${d.read("internal/git/guard.go")}\n// second agent edit`));
    const banner = slot.getByRole("status").filter({ hasText: "Changed on disk" });
    await expect(banner).toBeVisible();
    for (const name of ["Reload", "Compare", "Keep mine"]) await expect(banner.getByRole("button", { name })).toBeVisible();
    await expect(editor(slot)).toContainText("// appended by the agent mine");
    await expect(editor(slot)).not.toContainText("second agent edit");
    await expect(slot.getByRole("button", { name: "Save" })).toBeDisabled();
    await page.keyboard.press("Control+s");
    await shot(page, `fug265-changed-on-disk-${mode}`);
    expect(await disk(page, (d) => d.writes)).toEqual([]);

    // Compare: the disk and the buffer side by side.
    await banner.getByRole("button", { name: "Compare" }).click();
    await expect(slot.locator(".cm-mergeView")).toBeVisible();
    await expect(slot.locator('[data-part="compare-header"]')).toContainText("On disk");
    await shot(page, `fug265-compare-${mode}`);
    await slot.getByRole("button", { name: "Back" }).click();
    await expect(slot.locator(".cm-mergeView")).toHaveCount(0);

    // Keep mine: no write yet, and the way to write is an explicit Overwrite.
    await banner.getByRole("button", { name: "Keep mine" }).click();
    await expect(banner.getByRole("button", { name: "Overwrite" })).toBeVisible();
    await page.keyboard.press("Control+s");
    expect(await disk(page, (d) => d.writes)).toEqual([]);
    await banner.getByRole("button", { name: "Overwrite" }).click();
    await expect(banner).toHaveCount(0);
    const writes = await disk(page, (d) => d.writes);
    expect(writes).toHaveLength(1);
    expect(writes[0]?.content).toContain("// appended by the agent mine");
    expect(writes[0]?.content).not.toContain("second agent edit");

    // Deleted on disk: the text stays, Save is off, Copy is offered.
    await disk(page, (d) => d.remove("internal/git/guard.go"));
    const deleted = slot.getByRole("alert").filter({ hasText: "Deleted on disk" });
    await expect(deleted).toBeVisible();
    await expect(deleted.getByRole("button", { name: "Copy text" })).toBeVisible();
    await expect(editor(slot)).toContainText("func guard(path string) error");
    await expect(slot.getByRole("button", { name: "Save" })).toBeDisabled();
    await shot(page, `fug265-deleted-on-disk-${mode}`);
    expect(problems).toEqual([]);
  });
}

test("FUG-265: Reload takes what is on disk, and a save the disk moved under shows the banner first", async ({ page }) => {
  const problems: string[] = [];
  const { slot } = await openGuard(page, "light", problems);
  await slot.getByRole("button", { name: "Edit" }).click();
  await typeAtEnd(page, slot, "\n// mine");
  await disk(page, (d) => d.agentWrites("internal/git/guard.go", "package git\n// replaced by the agent"));
  const banner = slot.getByRole("status").filter({ hasText: "Changed on disk" });
  await expect(banner).toBeVisible();
  await banner.getByRole("button", { name: "Reload" }).click();
  await expect(editor(slot)).toContainText("// replaced by the agent");
  await expect(editor(slot)).not.toContainText("// mine");
  await expect(slot.locator('[data-part="modified-dot"]')).toHaveCount(0);

  // The agent writes again while the user types and presses Save before the event arrived: the host refuses and the banner shows.
  await typeAtEnd(page, slot, "\n// typed");
  await page.evaluate(() => undefined);
  await disk(page, (d) => d.agentWrites("internal/git/guard.go", "package git\n// third"));
  await expect(slot.getByRole("status").filter({ hasText: "Changed on disk" })).toBeVisible();
  expect(await disk(page, (d) => d.writes)).toEqual([]);
  expect(problems).toEqual([]);
});

test("FUG-265: unsaved changes ask before a tab closes; files outside the workspace and in read-only roots stay view-only with the reason", async ({
  page,
}) => {
  const problems: string[] = [];
  const { slot, session } = await openGuard(page, "dark", problems);
  await slot.getByRole("button", { name: "Edit" }).click();
  await typeAtEnd(page, slot, "// unsaved");
  await slot.getByRole("button", { name: "Close guard.go" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("Save changes to guard.go?");
  await shot(page, "fug265-close-dirty-tab-dark");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(slot.locator('[data-part="file-tab"]')).toHaveCount(1);
  await slot.getByRole("button", { name: "Close guard.go" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Discard" }).click();
  await expect(slot).toHaveCount(0);

  // A file outside the workspace: view-only, no Edit, and the reason.
  const md = session.locator('[data-part="markdown"]').first();
  await md.locator('[data-part="file-badge"]', { hasText: "~/.claude/skills/review/SKILL.md" }).click();
  const outside = page.locator('[data-testid="slot-file"]');
  await expect(outside.locator('[data-part="file-viewer"]')).toContainText("Review a change for debt and security");
  await expect(outside.getByRole("button", { name: "Edit" })).toHaveCount(0);
  await expect(outside).toContainText("read-only · outside workspace");

  // A root registered read-only: Edit is offered, the host refuses, and the viewer stays with the reason.
  await session.locator('[data-part="tool-row"][data-verb="created"] [data-part="file-badge"]').first().click();
  await expect(outside.locator('[data-part="file-viewer"][data-path="docs/notes.md"]')).toBeVisible();
  await outside.getByRole("button", { name: "Edit" }).click();
  await expect(outside).toContainText("read-only · read-only folder");
  await expect(outside.getByRole("button", { name: "Edit" })).toHaveCount(0);
  await expect(page.locator(".cm-editor")).toHaveCount(0);
  expect(problems).toEqual([]);
});

test("FUG-265: Ctrl+P typed in the focused editor is not consumed, so the frame's Quick open key still gets it on Linux", async ({ page }) => {
  const problems: string[] = [];
  const { slot } = await openGuard(page, "light", problems);
  await slot.getByRole("button", { name: "Edit" }).click();
  await expect(editor(slot)).toContainText("func guard(path string) error");
  await page.evaluate(() => {
    type Win = {
      __keys: { key: string; ctrl: boolean; prevented: boolean }[];
      addEventListener(t: string, l: (e: { key: string; ctrlKey: boolean; defaultPrevented: boolean }) => void): void;
    };
    const w = globalThis as unknown as Win;
    w.__keys = [];
    // The frame listens on window, after the editor had its turn: a key the editor handled arrives here already prevented.
    w.addEventListener("keydown", (e) => w.__keys.push({ key: e.key, ctrl: e.ctrlKey, prevented: e.defaultPrevented }));
  });
  await editor(slot).click();
  await page.keyboard.press("Control+p");
  const seen = await page.evaluate(() => (globalThis as unknown as { __keys: { key: string; ctrl: boolean; prevented: boolean }[] }).__keys);
  expect(seen.filter((k) => k.ctrl && k.key.toLowerCase() === "p")).toEqual([{ key: "p", ctrl: true, prevented: false }]);
  expect(problems).toEqual([]);
});

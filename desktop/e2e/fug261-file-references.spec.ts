import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-261: files and links in the transcript are interactive. Hover gives a quick look, a click opens the File slot
// beside the session (one tab per file), the context menu offers open, reveal and copy, a missing file is plain text,
// and a link badge has a hover card and a context menu. The renderer never reads the disk: the preview host answers.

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

type Bridge = { calls: string[][] };
const bridgeOf = (page: Page) => page.evaluate(() => (globalThis as unknown as { __shell: Bridge }).__shell.calls);

for (const mode of ["light", "dark"] as const) {
  test(`FUG-261 ${mode}: hover, File slot tabs, diff, context menu, missing file and link badges`, async ({ page, context }) => {
    const problems: string[] = [];
    page.on("pageerror", (err) => problems.push(err.message));
    page.on("console", (msg) => {
      if (msg.type() === "error") problems.push(msg.text());
    });
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    // The preload bridge of the real app: the page can only hand over the canonical path the host returned.
    await page.addInitScript(() => {
      const g = globalThis as unknown as { __shell: Bridge; fugue: unknown; __opened: string[] };
      g.__shell = { calls: [] };
      g.__opened = [];
      g.fugue = {
        requestPort: () => undefined,
        openLocalFile: async (p: string) => {
          g.__shell.calls.push(["open", p]);
          return "opened";
        },
        revealLocalFile: async (p: string) => {
          g.__shell.calls.push(["reveal", p]);
          return "revealed";
        },
      };
      (g as unknown as { open: (url: string) => null }).open = (url: string) => {
        g.__opened.push(url);
        return null;
      };
    });
    await page.setViewportSize({ width: 1400, height: 860 });
    await page.goto(`${server.url}/?session-preview=file-refs&theme=${mode}`, { waitUntil: "networkidle" });
    await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
    const session = page.locator('[data-testid="slot-preview"]');
    const fileSlot = page.locator('[data-testid="slot-file"]');
    await expect(fileSlot).toHaveCount(0);

    // The tool rows sit in the turn's work group; open the group, not the rows.
    const header = session.getByRole("button", { name: /Worked for/ });
    await header.press("Enter");
    await expect(header).toHaveAttribute("aria-expanded", "true");

    // Idle: a reference is one button, and no hover card or menu exists anywhere.
    await expect(page.locator('[data-slot="hover-card-content"], [data-part="file-context-menu"]')).toHaveCount(0);

    // Hover on the Read row's file: a quick look with the path, the size and the lines around the reference.
    const readBadge = session.locator('[data-part="tool-row"][data-verb="read"] [data-part="file-badge"]').first();
    await readBadge.hover();
    const card = page.locator('[data-part="file-ref-card"]');
    await expect(card).toBeVisible();
    await expect(card).toContainText("internal/git/guard.go");
    await expect(card).toContainText("func guard(path string) error");
    await expect(card.locator('[data-slot="code-block-line"]').first()).toBeVisible();
    await shot(page, `fug261-hover-card-${mode}`);

    // Click opens the File slot beside the session, scrolled to the line.
    await readBadge.click();
    await expect(fileSlot).toBeVisible();
    const tabs = fileSlot.locator('[data-part="file-tab"]');
    await expect(tabs).toHaveCount(1);
    await expect(fileSlot.locator('[data-part="file-viewer"][data-path="internal/git/guard.go"]')).toBeVisible();
    await expect(fileSlot.locator('[data-slot="code-block-line"][data-current="true"]').first()).toBeInViewport();

    // Another file adds a tab; the same file again focuses its tab instead of adding one.
    const md = session.locator('[data-part="markdown"]').first();
    await md.locator('[data-part="file-badge"]', { hasText: "cmd/fugue/main.go" }).click();
    await expect(tabs).toHaveCount(2);
    await md.locator('[data-part="file-badge"]', { hasText: "~/.claude/skills/review/SKILL.md" }).click();
    await expect(tabs).toHaveCount(3);
    await session.locator('[data-part="user-message"] [data-part="file-badge"]', { hasText: "internal/git/guard.go" }).click();
    await expect(tabs).toHaveCount(3);
    await expect(fileSlot.locator('[data-part="file-viewer"][data-path="internal/git/guard.go"]')).toBeVisible();

    // A file the turn edited offers its diff.
    await session.locator('[data-part="tool-row"][data-verb="edited"] [data-part="file-badge"]').first().click();
    await expect(tabs).toHaveCount(3);
    await fileSlot.getByRole("tab", { name: "Diff" }).click();
    await expect(fileSlot.locator('[data-part="file-diff"]')).toContainText("return ErrOutside");
    await shot(page, `fug261-file-slot-diff-${mode}`);
    await fileSlot.getByRole("tab", { name: "File" }).click();
    await expect(fileSlot.locator('[data-part="file-diff"]')).toHaveCount(0);

    // A file outside the workspace is shown like any other, and a tab closes.
    await fileSlot.getByRole("tab", { name: /SKILL\.md/ }).click();
    await expect(fileSlot.locator('[data-part="file-viewer"]')).toContainText("Review a change for debt and security");
    await shot(page, `fug261-file-slot-tabs-${mode}`);
    await fileSlot.getByRole("button", { name: "Close SKILL.md" }).click();
    await expect(tabs).toHaveCount(2);

    // Context menu: open with the default app, reveal and copy go through the bridge or the clipboard with the host's path.
    const mainBadge = md.locator('[data-part="file-badge"]', { hasText: "cmd/fugue/main.go" });
    await mainBadge.hover();
    await expect(page.locator('[data-part="file-ref-card"]')).toBeVisible();
    await mainBadge.click({ button: "right" });
    const menu = page.locator('[data-part="file-context-menu"]');
    await expect(menu).toBeVisible();
    for (const label of ["Open in File slot", "Open with default app", "Reveal in file manager", "Copy path", "Copy relative path"]) {
      await expect(menu.getByRole("menuitem", { name: label })).toBeVisible();
    }
    await shot(page, `fug261-context-menu-${mode}`);
    await menu.getByRole("menuitem", { name: "Reveal in file manager" }).click();
    await expect.poll(() => bridgeOf(page)).toEqual([["reveal", "/home/dev/fugue/desktop/cmd/fugue/main.go"]]);
    await mainBadge.click({ button: "right" });
    await page.locator('[data-part="file-context-menu"]').getByRole("menuitem", { name: "Copy relative path" }).click();
    expect(
      await page.evaluate(() => (globalThis as unknown as { navigator: { clipboard: { readText(): Promise<string> } } }).navigator.clipboard.readText()),
    ).toBe("cmd/fugue/main.go");
    await mainBadge.click({ button: "right" });
    await page.locator('[data-part="file-context-menu"]').getByRole("menuitem", { name: "Open with default app" }).click();
    await expect.poll(async () => (await bridgeOf(page)).at(-1)).toEqual(["open", "/home/dev/fugue/desktop/cmd/fugue/main.go"]);

    // A path the host says does not exist turns to plain text with a hint, never a dead link.
    const gone = md.locator('[data-part="file-badge"]', { hasText: "docs/gone.md" });
    await gone.hover();
    await expect(gone).toHaveAttribute("data-state", "missing");
    await expect(gone).toContainText("file not found");
    await expect(md.locator("button", { hasText: "docs/gone.md" })).toHaveCount(0);
    await expect(page.locator('[data-part="file-ref-card"]')).toHaveCount(0);
    await shot(page, `fug261-missing-file-${mode}`);

    // A binary file opens in the slot as a notice, not as text.
    await md.locator('[data-part="file-badge"]', { hasText: "assets/logo.bin" }).click();
    await expect(fileSlot.locator('[data-part="file-viewer"]')).toContainText("Binary file");

    // Link badge: the full address and domain on hover, open and copy in the context menu.
    const link = md.locator('[data-part="link-badge"]').first();
    await link.hover();
    const linkCard = page.locator('[data-part="link-card"]');
    await expect(linkCard).toContainText("github.com");
    await expect(linkCard).toContainText("https://github.com/syurodev/fugue/pull/12");
    await shot(page, `fug261-link-card-${mode}`);
    await link.click({ button: "right" });
    const linkMenu = page.locator('[data-part="link-context-menu"]');
    await expect(linkMenu.getByRole("menuitem", { name: "Open in browser" })).toBeVisible();
    await expect(linkMenu.getByRole("menuitem", { name: "Copy link" })).toBeVisible();
    await shot(page, `fug261-link-menu-${mode}`);
    await linkMenu.getByRole("menuitem", { name: "Open in browser" }).click();
    expect(await page.evaluate(() => (globalThis as unknown as { __opened: string[] }).__opened)).toEqual(["https://github.com/syurodev/fugue/pull/12"]);
    await link.click({ button: "right" });
    await page.locator('[data-part="link-context-menu"]').getByRole("menuitem", { name: "Copy link" }).click();
    expect(
      await page.evaluate(() => (globalThis as unknown as { navigator: { clipboard: { readText(): Promise<string> } } }).navigator.clipboard.readText()),
    ).toBe("https://github.com/syurodev/fugue/pull/12");

    expect(problems).toEqual([]);
  });
}

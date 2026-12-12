import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-266 (file editor FE-14, FE-E11): File | Diff shows what the agent changed this turn. The baseline is the host's copy
// of the file from the start of the turn, or, without one, the last version the tab saw, and the diff says which. A decision
// on a hunk is a buffer edit: Reject puts the old text back (undoable, never written to disk), Accept keeps the hunk. Saving is
// the existing conditional write. A change over the cap gets the plain diff, read-only, with the reason. The host is the
// preview host: its disk is `window.__fileDisk`, which plays the agent and the host's turn snapshot. Golden shots, light and dark.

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

type Baseline = { content: string; turnId?: string; existed?: boolean } | "too_large";
type Disk = {
  agentWrites(path: string, content: string): void;
  read(path: string): string | undefined;
  writes: { path: string; base: string; content: string }[];
  setBaseline(path: string, baseline: Baseline | null): void;
  baselineAsks: { sessionId: string; path: string }[];
};
const disk = async <T>(page: Page, run: (d: Disk) => T): Promise<T> => {
  const handle = await page.evaluateHandle(() => (globalThis as unknown as { __fileDisk: Disk }).__fileDisk);
  return handle.evaluate(run);
};

const GUARD_PATH = "internal/git/guard.go";
const IF_BLOCK = '\tif strings.Contains(path, "..") {\n\t\treturn ErrOutside\n\t}\n';

async function openSession(page: Page, mode: "light" | "dark", problems: string[]): Promise<Locator> {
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
  return session;
}

/** Opens guard.go from its Read row (a plain tab), or from its Edit row (a tab that carries the edit's own diff). */
async function openGuard(page: Page, session: Locator, from: "read" | "edit" = "read"): Promise<Locator> {
  const verb = from === "read" ? "read" : "edited";
  await session.locator(`[data-part="tool-row"][data-verb="${verb}"] [data-part="file-badge"]`).first().click();
  const slot = page.locator('[data-testid="slot-file"]');
  await expect(slot.locator(`[data-part="file-viewer"][data-path="${GUARD_PATH}"]`)).toBeVisible();
  return slot;
}

const diffTab = (slot: Locator) => slot.getByRole("tab", { name: "Diff" });
const editor = (slot: Locator) => slot.locator(".cm-content");
const hunkCount = (slot: Locator) => slot.locator('[data-part="hunk-count"]');
const reject = (slot: Locator) => slot.locator('.cm-hunk-button[name="reject"]');
const accept = (slot: Locator) => slot.locator('.cm-hunk-button[name="accept"]');

/** Gives the host's turn snapshot its copy of guard.go from the start of the turn (computed in the page, from what the disk holds). */
async function holdStartOfTurn(page: Page): Promise<void> {
  await page.evaluate(
    ({ ifBlock }) => {
      const g = globalThis as unknown as { __fileDisk: Disk };
      const now = g.__fileDisk.read("internal/git/guard.go") ?? "";
      g.__fileDisk.setBaseline("internal/git/guard.go", { content: now.replace(ifBlock, "").replace("strings.TrimSpace(path)", "path"), turnId: "turn-7" });
    },
    { ifBlock: IF_BLOCK },
  );
}

async function openReview(page: Page, mode: "light" | "dark", problems: string[]): Promise<{ slot: Locator; session: Locator }> {
  const session = await openSession(page, mode, problems);
  await holdStartOfTurn(page);
  const slot = await openGuard(page, session);
  await diffTab(slot).click();
  await expect(slot.locator('[data-part="file-diff"] .cm-editor')).toBeVisible();
  return { slot, session };
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-266 ${mode}: the baseline is the host's start-of-turn copy; the diff is unified with Accept and Reject on every hunk`, async ({ page }) => {
    const problems: string[] = [];
    const { slot } = await openReview(page, mode, problems);

    // The host was asked for this session's file, by its path inside the root.
    const asks = await disk(page, (d) => d.baselineAsks);
    expect(asks.length).toBeGreaterThan(0);
    expect(asks.every((a) => a.sessionId !== "" && a.path === "internal/git/guard.go")).toBe(true);

    await expect(slot.locator('[data-part="diff-bar"]')).toHaveAttribute("data-source", "turn");
    await expect(slot.locator('[data-part="baseline-label"]')).toHaveText("Since the agent's turn started");
    await expect(hunkCount(slot)).toHaveText("2 changes");
    await expect(slot.locator(".cm-deletedChunk")).toHaveCount(2);
    await expect(reject(slot)).toHaveCount(2);
    await expect(accept(slot)).toHaveCount(2);
    // The old text of the second hunk is the baseline's, the new text is the buffer's.
    await expect(slot.locator(".cm-deletedChunk").last()).toContainText("return path");
    await expect(editor(slot)).toContainText("return strings.TrimSpace(path)");
    await expect(slot.getByRole("button", { name: "Accept all" })).toBeEnabled();
    await expect(slot.getByRole("button", { name: "Reject all" })).toBeEnabled();
    // Nothing was written, and nothing is unsaved.
    await expect(slot.locator('[data-part="modified-dot"]')).toHaveCount(0);
    expect(await disk(page, (d) => d.writes)).toEqual([]);
    await shot(page, `fug266-unified-hunk-controls-${mode}`);

    // Back to File keeps the buffer; the diff is a view of it.
    await slot.getByRole("tab", { name: "File" }).click();
    await expect(slot.locator('[data-part="diff-bar"]')).toHaveCount(0);
    await expect(slot.locator(".cm-deletedChunk")).toHaveCount(0);
    await expect(editor(slot)).toContainText("return strings.TrimSpace(path)");
    expect(problems).toEqual([]);
  });

  test(`FUG-266 ${mode}: reject a hunk puts the old text back in the buffer, and only Save writes it`, async ({ page }) => {
    const problems: string[] = [];
    const { slot } = await openReview(page, mode, problems);
    const before = await disk(page, (d) => d.read("internal/git/guard.go"));
    expect(before).toContain(IF_BLOCK);

    // The first hunk is the check the agent added.
    await reject(slot).first().click();
    await expect(hunkCount(slot)).toHaveText("1 change");
    await expect(editor(slot)).not.toContainText('strings.Contains(path, "..")');
    await expect(slot.locator('[data-part="modified-dot"]')).toBeVisible();
    // The decision is a buffer edit only: the disk still holds the agent's version.
    expect(await disk(page, (d) => d.writes)).toEqual([]);
    expect(await disk(page, (d) => d.read("internal/git/guard.go"))).toBe(before);
    await shot(page, `fug266-after-reject-${mode}`);

    // Save is the existing conditional write of the buffer.
    await slot.getByRole("button", { name: "Save" }).click();
    await expect(slot.locator('[data-part="modified-dot"]')).toHaveCount(0);
    const writes = await disk(page, (d) => d.writes);
    expect(writes).toHaveLength(1);
    expect(writes[0]?.path).toBe("internal/git/guard.go");
    expect(writes[0]?.content).toBe((before ?? "").replace(IF_BLOCK, ""));
    expect(await disk(page, (d) => d.read("internal/git/guard.go"))).toBe(writes[0]?.content);
    // The host's copy is still the turn's, so the second hunk is still there to decide.
    await expect(hunkCount(slot)).toHaveText("1 change");
    expect(problems).toEqual([]);
  });

  test(`FUG-266 ${mode}: side by side shows both texts, and a reject there edits the buffer the same way`, async ({ page }) => {
    const problems: string[] = [];
    const { slot } = await openReview(page, mode, problems);
    await slot.getByRole("tab", { name: "Side by side" }).click();
    const pair = slot.locator(".cm-mergeView");
    await expect(pair).toBeVisible();
    await expect(pair.locator(".cm-mergeViewEditor")).toHaveCount(2);
    await expect(hunkCount(slot)).toHaveText("2 changes");
    await expect(slot.locator(".cm-merge-revert .cm-hunk-button")).toHaveCount(4);
    await shot(page, `fug266-side-by-side-${mode}`);

    await slot.locator('.cm-merge-revert .cm-hunk-button[name="reject"]').first().click();
    await expect(hunkCount(slot)).toHaveText("1 change");
    await expect(slot.locator('[data-part="modified-dot"]')).toBeVisible();
    expect(await disk(page, (d) => d.writes)).toEqual([]);
    // Undo, in the buffer's editor, brings the hunk back.
    await slot.locator(".cm-merge-b .cm-content").click();
    await page.keyboard.press("Control+z");
    await expect(hunkCount(slot)).toHaveText("2 changes");
    await expect(slot.locator('[data-part="modified-dot"]')).toHaveCount(0);

    // Accept in this layout keeps the hunk and writes nothing.
    await slot.locator('.cm-merge-revert .cm-hunk-button[name="accept"]').first().click();
    await expect(hunkCount(slot)).toHaveText("1 change");
    await expect(slot.locator('[data-part="modified-dot"]')).toHaveCount(0);
    expect(await disk(page, (d) => d.writes)).toEqual([]);
    expect(problems).toEqual([]);
  });
}

test("FUG-266: Accept all keeps every change, the buffer and the disk stay as they were, and undo brings the hunks back", async ({ page }) => {
  const problems: string[] = [];
  const { slot } = await openReview(page, "light", problems);
  const before = await disk(page, (d) => d.read("internal/git/guard.go"));
  await expect(hunkCount(slot)).toHaveText("2 changes");

  await slot.getByRole("button", { name: "Accept all" }).click();
  await expect(hunkCount(slot)).toHaveText("No changes");
  await expect(slot.locator(".cm-deletedChunk")).toHaveCount(0);
  await expect(slot.getByRole("button", { name: "Accept all" })).toBeDisabled();
  await expect(slot.getByRole("button", { name: "Reject all" })).toBeDisabled();
  await expect(editor(slot)).toContainText('strings.Contains(path, "..")');
  // Accepting changes no byte: the tab is not modified and nothing was written.
  await expect(slot.locator('[data-part="modified-dot"]')).toHaveCount(0);
  expect(await disk(page, (d) => d.writes)).toEqual([]);
  expect(await disk(page, (d) => d.read("internal/git/guard.go"))).toBe(before);

  // Accept is recorded in the undo history too.
  await editor(slot).click();
  await page.keyboard.press("Control+z");
  await expect(hunkCount(slot)).toHaveText("2 changes");
  expect(problems).toEqual([]);
});

test("FUG-266: Accept one hunk, Reject all, and undo of a reject", async ({ page }) => {
  const problems: string[] = [];
  const { slot } = await openReview(page, "light", problems);
  const before = (await disk(page, (d) => d.read("internal/git/guard.go"))) ?? "";

  await accept(slot).first().click();
  await expect(hunkCount(slot)).toHaveText("1 change");
  await expect(slot.locator('[data-part="modified-dot"]')).toHaveCount(0);

  // Reject all puts the whole baseline back as one edit. The accepted hunk is not a change any more, so it stays.
  await slot.getByRole("button", { name: "Reject all" }).click();
  await expect(hunkCount(slot)).toHaveText("No changes");
  await expect(slot.locator('[data-part="modified-dot"]')).toBeVisible();
  await expect(editor(slot)).toContainText("return path");
  await expect(editor(slot)).not.toContainText("strings.TrimSpace(path)");
  expect(await disk(page, (d) => d.writes)).toEqual([]);

  // One Ctrl+Z undoes the reject: the buffer is back, the tab is clean again, the hunk shows again.
  await editor(slot).click();
  await page.keyboard.press("Control+z");
  await expect(hunkCount(slot)).toHaveText("1 change");
  await expect(editor(slot)).toContainText("return strings.TrimSpace(path)");
  await expect(slot.locator('[data-part="modified-dot"]')).toHaveCount(0);

  // Reject one hunk with its own button, and undo that.
  await reject(slot).first().click();
  await expect(hunkCount(slot)).toHaveText("No changes");
  await expect(slot.locator('[data-part="modified-dot"]')).toBeVisible();
  await editor(slot).click();
  await page.keyboard.press("Control+z");
  await expect(hunkCount(slot)).toHaveText("1 change");
  await expect(slot.locator('[data-part="modified-dot"]')).toHaveCount(0);
  expect(await disk(page, (d) => d.read("internal/git/guard.go"))).toBe(before);
  expect(await disk(page, (d) => d.writes)).toEqual([]);
  expect(problems).toEqual([]);
});

test("FUG-266: a second turn replaces the baseline, so the diff is only that turn's", async ({ page }) => {
  const problems: string[] = [];
  const { slot } = await openReview(page, "light", problems);
  await expect(hunkCount(slot)).toHaveText("2 changes");

  // The agent's next turn appends a line; the host's copy is now the file as that turn started.
  await page.evaluate(() => {
    const g = globalThis as unknown as { __fileDisk: Disk };
    const now = g.__fileDisk.read("internal/git/guard.go") ?? "";
    g.__fileDisk.setBaseline("internal/git/guard.go", { content: now, turnId: "turn-8" });
    g.__fileDisk.agentWrites("internal/git/guard.go", `${now}\n// second turn`);
  });
  await expect(editor(slot)).toContainText("// second turn");
  await expect(hunkCount(slot)).toHaveText("1 change");
  await expect(slot.locator(".cm-deletedChunk")).toHaveCount(1);
  expect(problems).toEqual([]);
});

for (const mode of ["light", "dark"] as const) {
  test(`FUG-266 ${mode}: with no turn snapshot the diff falls back to the last version the tab saw, and says so`, async ({ page }) => {
    const problems: string[] = [];
    const session = await openSession(page, mode, problems);
    const slot = await openGuard(page, session);
    // No snapshot, and the tab has not seen the file change yet: nothing to compare with, so no Diff switch.
    await expect(diffTab(slot)).toHaveCount(0);

    // The agent writes while the tab shows the file: the tab learns of it, and the version it showed is the baseline.
    await disk(page, (d) => d.agentWrites("internal/git/guard.go", `${d.read("internal/git/guard.go")}\n\n// added by the agent without a snapshot`));
    await expect(slot.locator('[data-part="updated-chip"]')).toContainText("Updated by agent");
    await diffTab(slot).click();
    await expect(slot.locator('[data-part="diff-bar"]')).toHaveAttribute("data-source", "seen");
    await expect(slot.locator('[data-part="baseline-label"]')).toHaveText("Since the last version this tab saw");
    await expect(slot.locator('[data-part="baseline-label"]')).toHaveAttribute("title", /No start-of-turn snapshot is held/);
    await expect(hunkCount(slot)).toHaveText("1 change");
    await expect(editor(slot)).toContainText("// added by the agent without a snapshot");
    await shot(page, `fug266-fallback-baseline-${mode}`);

    // The snapshot arrives (the turn ended): the label changes with the baseline.
    await holdStartOfTurn(page);
    await disk(page, (d) => d.agentWrites("internal/git/guard.go", `${d.read("internal/git/guard.go")} `));
    await expect(slot.locator('[data-part="diff-bar"]')).toHaveAttribute("data-source", "turn");
    expect(problems).toEqual([]);
  });

  test(`FUG-266 ${mode}: a change over the cap shows the plain diff, read-only, and says why`, async ({ page }) => {
    const problems: string[] = [];
    const session = await openSession(page, mode, problems);
    // The start-of-turn copy is far over what the editor diffs.
    await page.evaluate(() => {
      const g = globalThis as unknown as { __fileDisk: Disk };
      g.__fileDisk.setBaseline("internal/git/guard.go", { content: "// generated\n".repeat(30_000), turnId: "turn-7" });
    });
    // Opened from the agent's edit, so the tab carries that edit's plain diff.
    const slot = await openGuard(page, session, "edit");
    await diffTab(slot).click();
    const diff = slot.locator('[data-part="file-diff"]');
    await expect(diff).toHaveAttribute("data-mode", "plain");
    await expect(diff).toContainText("Too large to diff: a side is over 256 KiB.");
    await expect(diff).toContainText("return ErrOutside");
    // No editor, no hunk controls, and no way to decide anything.
    await expect(slot.locator(".cm-editor")).toHaveCount(0);
    await expect(slot.getByRole("button", { name: "Accept all" })).toHaveCount(0);
    await expect(slot.locator(".cm-hunk-button")).toHaveCount(0);
    await shot(page, `fug266-over-cap-${mode}`);

    // The host's own limit says the same: it keeps no copy of a file over 1 MiB.
    await page.evaluate(() => {
      const g = globalThis as unknown as { __fileDisk: Disk };
      g.__fileDisk.setBaseline("internal/git/guard.go", "too_large");
      g.__fileDisk.agentWrites("internal/git/guard.go", `${g.__fileDisk.read("internal/git/guard.go")}\n// again`);
    });
    await expect(diff).toContainText("The host keeps no start-of-turn copy of a file over 1 MiB.");
    expect(await disk(page, (d) => d.writes)).toEqual([]);
    expect(problems).toEqual([]);
  });
}

test("FUG-266: a file that cannot be edited gets the diff to read, with no decisions", async ({ page }) => {
  const problems: string[] = [];
  const session = await openSession(page, "light", problems);
  await page.evaluate(() => {
    const g = globalThis as unknown as { __fileDisk: Disk };
    g.__fileDisk.setBaseline("docs/notes.md", { content: "# Notes\n\nThe guard rejects segments.", turnId: "turn-7" });
  });
  await session.locator('[data-part="tool-row"][data-verb="created"] [data-part="file-badge"]').first().click();
  const slot = page.locator('[data-testid="slot-file"]');
  await expect(slot.locator('[data-part="file-viewer"][data-path="docs/notes.md"]')).toBeVisible();
  await slot.getByRole("button", { name: "Edit" }).click();
  await expect(slot).toContainText("read-only · read-only folder");
  await diffTab(slot).click();
  await expect(slot.locator('[data-part="file-diff"]')).toHaveAttribute("data-mode", "read-only");
  await expect(slot.locator(".cm-deletedChunk")).toHaveCount(1);
  await expect(slot.locator('[data-part="hunk-count"]')).toHaveText("1 change");
  await expect(slot.locator(".cm-hunk-button")).toHaveCount(0);
  await expect(slot.getByRole("button", { name: "Accept all" })).toHaveCount(0);
  await expect(slot.getByRole("button", { name: "Reject all" })).toHaveCount(0);
  expect(await disk(page, (d) => d.writes)).toEqual([]);
  expect(problems).toEqual([]);
});

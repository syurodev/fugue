import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-272: while the session's agent turn runs, File | Diff is still against the baseline of the turn before (the host takes its copy
// when a turn ends), so the diff bar says so, and says it until the new baseline has been read. Accept and Reject stay available:
// a reject during the turn is an ordinary buffer edit. The host is the preview host: `window.__fileDisk` plays the agent and the
// host's turn snapshot, and `host.setSessionState` starts and ends the turn. Golden shots, light and dark.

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
  read(path: string): string | undefined;
  writes: { path: string; base: string; content: string }[];
  setBaseline(path: string, baseline: { content: string; turnId?: string; existed?: boolean } | null): void;
};
const disk = async <T>(page: Page, run: (d: Disk) => T): Promise<T> => {
  const handle = await page.evaluateHandle(() => (globalThis as unknown as { __fileDisk: Disk }).__fileDisk);
  return handle.evaluate(run);
};
const setSessionState = (page: Page, state: string) =>
  page.evaluate(
    (st) =>
      (globalThis as unknown as { __fuguePreview: { host: { setSessionState(id: string, state: string): void } } }).__fuguePreview.host.setSessionState(
        "s1",
        st,
      ),
    state,
  );

const GUARD_PATH = "internal/git/guard.go";
const IF_BLOCK = '\tif strings.Contains(path, "..") {\n\t\treturn ErrOutside\n\t}\n';
const hunkCount = (slot: Locator) => slot.locator('[data-part="hunk-count"]');
const bar = (slot: Locator) => slot.locator('[data-part="diff-bar"]');
const label = (slot: Locator) => slot.locator('[data-part="baseline-label"]');

async function openReview(page: Page, mode: "light" | "dark", problems: string[], width = 1400): Promise<Locator> {
  page.on("pageerror", (err) => problems.push(err.message));
  page.on("console", (msg) => {
    if (msg.type() === "error") problems.push(msg.text());
  });
  await page.setViewportSize({ width, height: 860 });
  await page.goto(`${server.url}/?session-preview=file-editor&theme=${mode}`, { waitUntil: "networkidle" });
  const session = page.locator('[data-testid="slot-preview"]');
  const header = session.getByRole("button", { name: /Worked for/ });
  await header.press("Enter");
  await expect(header).toHaveAttribute("aria-expanded", "true");
  // The host holds guard.go from the start of the turn before.
  await page.evaluate(
    ({ ifBlock }) => {
      const g = globalThis as unknown as { __fileDisk: Disk };
      const now = g.__fileDisk.read("internal/git/guard.go") ?? "";
      g.__fileDisk.setBaseline("internal/git/guard.go", { content: now.replace(ifBlock, "").replace("strings.TrimSpace(path)", "path"), turnId: "turn-7" });
    },
    { ifBlock: IF_BLOCK },
  );
  await session.locator('[data-part="tool-row"][data-verb="read"] [data-part="file-badge"]').first().click();
  const slot = page.locator('[data-testid="slot-file"]');
  await expect(slot.locator(`[data-part="file-viewer"][data-path="${GUARD_PATH}"]`)).toBeVisible();
  await slot.getByRole("tab", { name: "Diff" }).click();
  await expect(slot.locator('[data-part="file-diff"] .cm-editor')).toBeVisible();
  return slot;
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-272 ${mode}: a running turn is marked on the diff bar, and the mark goes when the turn ends and the new baseline is read`, async ({ page }) => {
    const problems: string[] = [];
    const slot = await openReview(page, mode, problems);

    // No turn runs: the bar is as FUG-266 made it.
    await expect(label(slot)).toHaveText("Since the agent's turn started");
    await expect(slot.locator('[data-part="running-dot"]')).toHaveCount(0);
    await expect(bar(slot)).not.toHaveAttribute("data-turn-running", /.*/);

    // A turn starts.
    await setSessionState(page, "running");
    await expect(bar(slot)).toHaveAttribute("data-turn-running", "true");
    await expect(label(slot)).toHaveText("Turn running, since previous turn started");
    await expect(label(slot)).toHaveAttribute("title", /still working.*can mix the edits of two turns/);
    await expect(slot.locator('[data-part="running-dot"]')).toBeVisible();
    await expect(hunkCount(slot)).toHaveText("2 changes");
    await shot(page, `fug272-turn-running-${mode}`);

    // Accept and Reject stay available during the turn: a reject is an ordinary buffer edit, never written.
    await expect(slot.getByRole("button", { name: "Accept all" })).toBeEnabled();
    await expect(slot.getByRole("button", { name: "Reject all" })).toBeEnabled();
    await slot.locator('.cm-hunk-button[name="reject"]').first().click();
    await expect(hunkCount(slot)).toHaveText("1 change");
    await expect(slot.locator('[data-part="modified-dot"]')).toBeVisible();
    expect(await disk(page, (d) => d.writes)).toEqual([]);
    await expect(label(slot)).toHaveText("Turn running, since previous turn started");

    // The turn ends: the host's copy of the file is now from the start of that turn, and the mark goes with the new baseline.
    await page.evaluate(() => {
      const g = globalThis as unknown as { __fileDisk: Disk };
      g.__fileDisk.setBaseline("internal/git/guard.go", { content: g.__fileDisk.read("internal/git/guard.go") ?? "", turnId: "turn-8" });
    });
    await setSessionState(page, "ready");
    await expect(bar(slot)).not.toHaveAttribute("data-turn-running", /.*/);
    await expect(slot.locator('[data-part="running-dot"]')).toHaveCount(0);
    await expect(label(slot)).toHaveText("Since the agent's turn started");
    await expect(bar(slot)).toHaveAttribute("data-source", "turn");
    // The new baseline is the file the turn started from, so only what the buffer holds beyond it is a change.
    await expect(hunkCount(slot)).toHaveText("1 change");
    await shot(page, `fug272-turn-ended-${mode}`);
    expect(problems).toEqual([]);
  });
}

test("FUG-272: a turn waiting for an approval is still a running turn", async ({ page }) => {
  const problems: string[] = [];
  const slot = await openReview(page, "light", problems);
  await setSessionState(page, "awaiting_approval");
  await expect(bar(slot)).toHaveAttribute("data-turn-running", "true");
  await setSessionState(page, "ready");
  await expect(bar(slot)).not.toHaveAttribute("data-turn-running", /.*/);
  expect(problems).toEqual([]);
});

test("FUG-272: in a narrow slot the marked bar keeps the layout, the label is cut with the full text in its tooltip", async ({ page }) => {
  const problems: string[] = [];
  const slot = await openReview(page, "light", problems, 760);
  await setSessionState(page, "running");
  await expect(bar(slot)).toHaveAttribute("data-turn-running", "true");
  const fits = await bar(slot).evaluate((el) => el.scrollWidth <= el.clientWidth + 1);
  expect(fits).toBe(true);
  await expect(label(slot)).toHaveAttribute("title", /Compared with the file as it was when the previous agent turn that changed it started/);
  await expect(slot.getByRole("button", { name: "Accept all" })).toBeVisible();
  expect(problems).toEqual([]);
});

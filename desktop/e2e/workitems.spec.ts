import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

const SCALES = [
  { label: "100", width: 1280, height: 900, deviceScaleFactor: 1 },
  { label: "125", width: 1024, height: 720, deviceScaleFactor: 1.25 },
] as const;

async function settled(page: Page) {
  // Menus and popovers animate for a moment; a shot taken inside one shows half a frame.
  await page.waitForFunction(() => {
    const doc = (globalThis as unknown as { document: { querySelector: (s: string) => { hasAttribute: (n: string) => boolean } | null } }).document;
    return doc.querySelector("[data-starting-style]") === null && doc.querySelector("[data-ending-style]") === null;
  });
  await settle(page);
}

async function shot(page: Page, name: string) {
  await settled(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

async function open(page: Page, theme: "light" | "dark", scene: "list" | "detail") {
  await page.goto(`${server.url}/?workitems-preview=1&scene=${scene}&theme=${theme}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    const doc = (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document;
    await doc.fonts.ready;
  });
  await expect(page.locator('[data-part="workitems-list"]')).toBeVisible();
}

function collectErrors(page: Page, errors: string[]) {
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
}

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

test.describe("Tasks rail (TH-E08, TH-E10)", () => {
  for (const scale of SCALES) {
    for (const theme of ["light", "dark"] as const) {
      test(`TH-E08 golden shots (${theme}, ${scale.label}%): list with three status groups, and the detail pane`, async ({ browser }) => {
        const context = await browser.newContext({ viewport: { width: scale.width, height: scale.height }, deviceScaleFactor: scale.deviceScaleFactor });
        const page = await context.newPage();
        const errors: string[] = [];
        collectErrors(page, errors);

        // The list: sidebar views, status groups with counts, every column.
        await open(page, theme, "list");
        await expect(page.getByTestId("workitem-row")).toHaveCount(6);
        await expect(page.getByTestId("workitem-group")).toHaveCount(3);
        await shot(page, `th-e08-workitems-list-${theme}-${scale.label}`);

        // The detail opened beside the list: header, Overview tab with agents, PR and repos.
        await open(page, theme, "detail");
        await expect(page.locator('[data-part="workitem-detail"]')).toBeVisible();
        await expect(page.getByTestId("workitem-pr")).toContainText("#131");
        await shot(page, `th-e08-workitems-detail-${theme}-${scale.label}`);
        // The checklist tab beside the agent todos.
        await page.getByRole("tab", { name: "Checklist" }).click();
        await expect(page.getByTestId("workitem-checklist")).toBeVisible();

        expect(errors).toEqual([]);
        await context.close();
      });
    }
  }

  test("TH-E10: J/K move the selection, Enter opens the detail, Esc closes it, / filters, N starts a session", async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const errors: string[] = [];
    collectErrors(page, errors);
    await open(page, "light", "list");

    // J moves down, K moves back up (aria-current follows the selection).
    await expect(page.locator('[data-testid="workitem-row"][aria-current="true"]')).toHaveCount(0);
    await page.keyboard.press("j");
    await expect(page.locator('[data-testid="workitem-row"][aria-current="true"]')).toHaveAttribute("data-item-key", "PROJ-123");
    await page.keyboard.press("j");
    await expect(page.locator('[data-testid="workitem-row"][aria-current="true"]')).toHaveAttribute("data-item-key", "OPS-41");
    await page.keyboard.press("k");
    await expect(page.locator('[data-testid="workitem-row"][aria-current="true"]')).toHaveAttribute("data-item-key", "PROJ-123");

    // Enter opens the detail of the selected item in a companion slot.
    await page.keyboard.press("Enter");
    await expect(page.locator('[data-part="workitem-detail"]')).toBeVisible();
    await expect(page.locator('[data-part="workitem-detail"]')).toHaveAttribute("data-item-key", "PROJ-123");

    // Esc in the detail slot closes it again; the list keeps its content.
    await page.keyboard.press("Escape");
    await expect(page.locator('[data-part="workitem-detail"]')).toHaveCount(0);
    await expect(page.getByTestId("workitem-row").first()).toBeVisible();

    // / focuses the filter; typing narrows the rows; Esc clears it.
    await page.keyboard.press("/");
    await expect(page.locator('input[aria-label="Filter work items"]')).toBeFocused();
    await page.keyboard.type("OPS");
    await expect(page.getByTestId("workitem-row")).toHaveCount(2);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("workitem-row")).toHaveCount(6);

    // N opens a draft session for the selected item with the key prefilled.
    // Focus is still in the filter after Esc, so select a row with a click first.
    await page.getByTestId("workitem-row").filter({ hasText: "PROJ-123" }).click();
    await page.keyboard.press("n");
    await expect(page.locator('[data-testid="draft-empty-state"]')).toBeVisible();
    await expect(page.locator("textarea").last()).toHaveValue("PROJ-123");

    expect(errors).toEqual([]);
    await context.close();
  });

  test("stale cue, collapsible groups, the Display menu, and the sidebar views", async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const errors: string[] = [];
    collectErrors(page, errors);
    await open(page, "light", "list");

    // The stale cue on a snapshot older than a day (PROJ-118, 30 h).
    await expect(page.locator('[data-testid="workitem-row"][data-item-key="PROJ-118"]').getByTestId("workitem-stale")).toBeVisible();

    // Collapse the todo group, then reopen it.
    const todoGroup = page.locator('[data-testid="workitem-group"][data-group-id="status:todo"]');
    await todoGroup.locator("button").click();
    await expect(todoGroup).toHaveAttribute("data-collapsed", "true");
    await todoGroup.locator("button").click();
    await expect(todoGroup).not.toHaveAttribute("data-collapsed");

    // Display: group by project, then hide the pull request column.
    await page.getByRole("button", { name: "Display" }).click();
    await page.getByRole("menuitemradio", { name: "Project" }).click();
    await expect(page.locator('[data-testid="workitem-group"][data-group-id="project:PROJ"]')).toBeVisible();
    await page.keyboard.press("Escape");
    await page.getByRole("button", { name: "Display" }).click();
    await page.getByRole("menuitemcheckbox", { name: "Pull requests" }).click();
    await expect(page.locator('[data-testid="workitem-row"]').first().locator(".lucide-git-pull-request")).toHaveCount(0);
    await page.keyboard.press("Escape");

    // The sidebar switches the list to the Mine view (the host answers two items there).
    const sidebar = page.getByRole("complementary", { name: "Task views" });
    await sidebar.getByRole("button", { name: /^Mine/ }).click();
    await expect(page.getByTestId("workitem-row")).toHaveCount(2);

    expect(errors).toEqual([]);
    await context.close();
  });

  test("Detail tabs: Add repo, checklist edit, activity dismiss, note save, New session prefill", async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const errors: string[] = [];
    collectErrors(page, errors);
    await open(page, "light", "detail");

    // Overview: the PR with its CI color, roots, and the Add repo form.
    await expect(page.getByTestId("workitem-pr")).toContainText("#131");
    await page.getByTestId("workitem-add-repo").click();
    await page.getByLabel("Repository name").fill("core");
    await page.getByRole("button", { name: "Add", exact: true }).click();
    await expect(page.getByTestId("workitem-root")).toHaveCount(2);

    // Checklist: add a step on Enter.
    await page.getByRole("tab", { name: "Checklist" }).click();
    await page.getByLabel("Add a checklist step").fill("write the runbook");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("workitem-checklist")).toContainText("write the runbook");

    // Activity: dismiss the suggested link.
    await page.getByRole("tab", { name: /Activity/ }).click();
    const suggested = page.getByTestId("workitem-activity-row").filter({ hasText: "sess-idle" });
    await suggested.getByRole("button").click();
    await expect(page.getByTestId("workitem-activity-row")).toHaveCount(2);

    // Note: edit and save.
    await page.getByRole("tab", { name: "Note", exact: true }).click();
    await page.getByTestId("workitem-note").fill("Keep the retention note until the archive job lands.");
    await page.getByTestId("workitem-note-save").click();
    await expect(page.getByTestId("workitem-note")).toHaveValue("Keep the retention note until the archive job lands.");

    // New session: a draft with the item's key as the first message.
    await page.getByTestId("workitem-new-session").click();
    await expect(page.locator('[data-testid="draft-empty-state"]')).toBeVisible();
    await expect(page.locator("textarea").last()).toHaveValue("PROJ-118");

    expect(errors).toEqual([]);
    await context.close();
  });
});

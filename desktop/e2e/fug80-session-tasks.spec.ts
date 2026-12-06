import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-80: the session header's task dropdown (C1) and the task card in the transcript (C2).
// TH-E08 golden shots (light and dark, ui100 and ui125) and TH-E10 dropdown keyboard.

const SCALES = [
  { label: "ui100", width: 1280, height: 900, deviceScaleFactor: 1 },
  { label: "ui125", width: 1024, height: 720, deviceScaleFactor: 1.25 },
] as const;

type Win = { __fuguePreview?: { opened: { in: string; pane: { kind: string; itemId?: string; title?: string } }[] } };

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

async function open(page: Page, scenario: "tasks" | "tasks-none", theme: "light" | "dark") {
  await page.goto(`${server.url}/?session-preview=${scenario}&theme=${theme}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

async function settled(page: Page) {
  await page.waitForFunction(() => {
    const doc = (globalThis as unknown as { document: { querySelector: (s: string) => unknown } }).document;
    return doc.querySelector("[data-starting-style]") === null && doc.querySelector("[data-ending-style]") === null;
  });
  await page.waitForTimeout(250);
}

async function shot(page: Page, name: string) {
  await settled(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

async function openedPanes(page: Page) {
  return page.evaluate(() => (globalThis as unknown as { window: Win }).window.__fuguePreview?.opened ?? []);
}

async function expandWork(page: Page) {
  const group = page.locator('[data-part="work-group"]').first();
  await group.getByRole("button", { name: /Worked for/ }).click();
  for (const row of await group.locator('[data-part="tool-row"]').all()) {
    const toggle = row.getByRole("button").first();
    if ((await toggle.getAttribute("aria-expanded")) === "false") await toggle.click();
  }
}

for (const scale of SCALES) {
  for (const theme of ["light", "dark"] as const) {
    test(`TH-E08 golden shots (${theme}, ${scale.label}): dropdown with 5 items and a suggestion, the C2 card, and Link task`, async ({ browser }) => {
      const context = await browser.newContext({ viewport: { width: scale.width, height: scale.height }, deviceScaleFactor: scale.deviceScaleFactor });
      const page = await context.newPage();
      const errors: string[] = [];
      page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
      page.on("console", (msg) => {
        if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
      });

      // (a) One button: the most recently touched item and the count of the rest.
      await open(page, "tasks", theme);
      const button = page.getByTestId("task-button");
      await expect(button).toContainText("PROJ-123");
      await expect(button).toContainText("+4");
      await button.click();
      const dropdown = page.locator('[data-part="task-dropdown"]');
      await expect(dropdown).toBeVisible();
      await expect(dropdown.getByTestId("task-option")).toHaveCount(6);
      await expect(dropdown.getByTestId("task-section-linked").getByTestId("task-option")).toHaveCount(5);
      await expect(dropdown.getByTestId("task-section-suggested").getByTestId("task-option")).toHaveCount(1);
      await expect(dropdown.getByTestId("open-tasks")).toBeVisible();
      await page.keyboard.press("ArrowDown");
      await page.keyboard.press("ArrowDown");
      await expect(dropdown.locator('[aria-selected="true"]')).toHaveAttribute("data-item-key", "PROJ-118");
      await shot(page, `fug80-dropdown-${theme}-${scale.label}`);
      await page.keyboard.press("Escape");
      await expect(dropdown).toHaveCount(0);

      // (b) The C2 card in the transcript, then its raw output one toggle away.
      await expandWork(page);
      const card = page.getByTestId("task-card");
      await expect(card).toBeVisible();
      await expect(card).toContainText("PROJ-123");
      await expect(card).toContainText("In Review");
      await expect(card).toContainText("Fix the retry policy for flaky vendor calls");
      await expect(card).toContainText(/read \d+m ago/);
      await shot(page, `fug80-task-card-${theme}-${scale.label}`);

      // (c) A session with no items: the button says Link task.
      await open(page, "tasks-none", theme);
      await expect(page.getByTestId("task-button")).toHaveText("Link task");
      await shot(page, `fug80-link-task-${theme}-${scale.label}`);

      expect(errors).toEqual([]);
      await context.close();
    });
  }
}

test("C2: the card opens the detail in the companion slot and the raw output stays reachable", async ({ page }) => {
  await open(page, "tasks", "light");
  await expandWork(page);
  await page.getByTestId("task-card").click();
  expect(await openedPanes(page)).toContainEqual({
    in: "new",
    pane: { kind: "workitems", title: "PROJ-123", subtitle: "Fix the retry policy for flaky vendor calls", itemId: "item-123" },
  });

  await page.getByRole("tab", { name: "Raw" }).click();
  await expect(page.getByTestId("task-card")).toHaveCount(0);
  await expect(page.getByText('"summary"').first()).toBeVisible();
  await page.getByRole("tab", { name: "Card" }).click();
  await expect(page.getByTestId("task-card")).toBeVisible();
});

test("TH-E10: ↑↓ select, Enter opens the detail, Backspace dismisses the link", async ({ page }) => {
  await open(page, "tasks", "light");
  await page.getByTestId("task-button").click();
  const options = page.getByTestId("task-option");
  await expect(options).toHaveCount(6);
  const selected = page.locator('[data-testid="task-option"][aria-selected="true"]');
  await expect(selected).toHaveCount(0);

  // The search field keeps focus; the arrows walk linked items, then the suggestion.
  await expect(page.getByLabel("Search tasks or link a Jira key or URL")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(selected).toHaveAttribute("data-item-key", "PROJ-123");
  await page.keyboard.press("ArrowDown");
  await expect(selected).toHaveAttribute("data-item-key", "PROJ-118");
  await page.keyboard.press("ArrowUp");
  await expect(selected).toHaveAttribute("data-item-key", "PROJ-123");
  for (let i = 0; i < 9; i++) await page.keyboard.press("ArrowDown");
  await expect(selected).toHaveAttribute("data-item-key", "PROJ-131");
  await expect(selected).toHaveAttribute("data-state", "suggested");

  // Backspace dismisses the suggestion: it leaves the list and the selection moves up.
  await page.keyboard.press("Backspace");
  await expect(options).toHaveCount(5);
  await expect(page.locator('[data-testid="task-option"][data-item-key="PROJ-131"]')).toHaveCount(0);
  await expect(selected).toHaveAttribute("data-item-key", "PAY-7");

  // Backspace dismisses a linked item as well; the button count follows.
  await page.keyboard.press("Backspace");
  await expect(options).toHaveCount(4);
  await expect(page.getByTestId("task-button")).toContainText("+3");

  // Backspace in a non-empty search edits the text and dismisses nothing.
  await page.keyboard.type("PROJ");
  await page.keyboard.press("Backspace");
  await expect(page.getByLabel("Search tasks or link a Jira key or URL")).toHaveValue("PRO");
  await expect(page.getByTestId("task-button")).toContainText("+3");
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");

  // Enter opens the selected item's detail in the companion slot and closes the dropdown.
  await expect(page.locator('[data-part="task-dropdown"]')).toHaveCount(0);
  await page.getByTestId("task-button").click();
  await expect(page.getByLabel("Search tasks or link a Jira key or URL")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await expect(selected).toHaveAttribute("data-item-key", "PROJ-118");
  await page.keyboard.press("Enter");
  expect(await openedPanes(page)).toContainEqual({
    in: "new",
    pane: { kind: "workitems", title: "PROJ-118", subtitle: "Webhook hardening for the event fan-out", itemId: "item-118" },
  });
  await expect(page.locator('[data-part="task-dropdown"]')).toHaveCount(0);
});

test("C1: the search filters items and accepts a Jira key or URL to link", async ({ page }) => {
  await open(page, "tasks-none", "light");
  await page.getByTestId("task-button").click();
  await expect(page.getByLabel("Search tasks or link a Jira key or URL")).toBeFocused();
  await expect(page.getByTestId("task-option")).toHaveCount(0);
  await expect(page.getByText("No task linked to this session yet.")).toBeVisible();

  await page.keyboard.type("https://acme.atlassian.net/browse/OPS-41");
  await expect(page.getByTestId("task-action")).toContainText("Link OPS-41 to this session");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("task-option")).toHaveCount(1);
  await expect(page.getByTestId("task-option")).toHaveAttribute("data-item-key", "OPS-41");
  await expect(page.getByTestId("task-button")).toContainText("OPS-41");
});

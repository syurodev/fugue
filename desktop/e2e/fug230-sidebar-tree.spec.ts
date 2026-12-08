import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-230: the sidebar groups a workspace as branch > lead session > member sessions. One workspace holds a team
// of a lead and three members and a lone session on `main`, and one session on a second branch in its own worktree.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

const sidebar = (page: Page) => page.getByTestId("app-sidebar");
const tree = (page: Page) => sidebar(page).getByRole("tree", { name: "fugue sessions" });
const items = (page: Page) => tree(page).getByRole("treeitem");
const item = (page: Page, name: RegExp) => tree(page).getByRole("treeitem", { name });

async function open(page: Page, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?app-host=1&scenario=tree&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(tree(page)).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

async function shot(page: Page, name: string): Promise<void> {
  await settle(page);
  const file = path.join(SHOTS_DIR, `fug230-${name}.png`);
  await sidebar(page).screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(1_000);
}

const levels = async (rows: Locator) => rows.evaluateAll((els) => els.map((el) => Number(el.getAttribute("aria-level"))));

for (const mode of ["light", "dark"] as const) {
  test(`FUG-230 ${mode}: branches hold the lead, its members nest under it, and a collapsed group is remembered`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, mode);

    // Two branches; the second is a separate worktree and shows its folder.
    await expect(item(page, /^Branch main, 5 sessions$/)).toBeVisible();
    await expect(item(page, /^Branch feature\/login, worktree fugue-login, 1 session$/)).toBeVisible();
    await expect(item(page, /^Branch feature\/login/)).toContainText("fugue-login");
    // Branch (1), lead and lone (2), members (3); the lead names its members and the team's state in words.
    expect(await levels(items(page))).toEqual([1, 2, 3, 3, 3, 2, 1, 2]);
    const lead = item(page, /team lead lead, 3 members, team running/);
    await expect(lead).toHaveAttribute("aria-expanded", "true");
    await expect(lead).toContainText("3 members");
    await expect(lead).toContainText("running");

    // A member row: role, model, state and age, with the vendor in its accessible name.
    const tester = item(page, /^tester, team member, agy gemini-3\.8-flash, waiting quota reached, 31m ago$/);
    await expect(tester).toContainText("tester");
    await expect(tester).toContainText("gemini-3.8-flash");
    await expect(tester).toContainText("waiting");
    await expect(tester).toContainText("31m");
    await expect(item(page, /^architect, team member, claude claude-sonnet-4-6, ready, 12m ago$/)).toBeVisible();

    // Long names are cut and nothing overflows the sidebar; the full text is in the tooltip.
    const overflow = await items(page).evaluateAll((els) => els.filter((el) => el.scrollWidth > el.clientWidth + 1).length);
    expect(overflow).toBe(0);
    const box = await sidebar(page).boundingBox();
    for (const row of await items(page).all()) {
      const rb = await row.boundingBox();
      expect(rb && box && rb.x + rb.width <= box.x + box.width + 1).toBe(true);
    }
    const longRole = item(page, /^backend-implementer-with-a-very-long-role-name, team member/);
    await longRole.hover();
    await expect(page.getByText(/backend-implementer-with-a-very-long-role-name · Add the host fields · codex gpt-5\.2-codex · running/)).toBeVisible();
    await page.mouse.move(0, 0);
    await shot(page, `tree-${mode}`);

    // Collapse the lead with the mouse on its chevron: its members go, the count stays.
    await lead.locator('[data-part="tree-chevron"]').click();
    await expect(lead).toHaveAttribute("aria-expanded", "false");
    expect(await levels(items(page))).toEqual([1, 2, 2, 1, 2]);
    await expect(lead).toContainText("3 members");
    await shot(page, `collapsed-${mode}`);

    // It comes back after a reload.
    await page.evaluate(`globalThis.dispatchEvent(new Event("pagehide"))`);
    await page.reload({ waitUntil: "networkidle" });
    await expect(item(page, /team lead lead, 3 members/)).toHaveAttribute("aria-expanded", "false");
    await item(page, /team lead lead, 3 members/)
      .locator('[data-part="tree-chevron"]')
      .click();
    await expect(items(page)).toHaveCount(8);
    expect(errors).toEqual([]);
  });
}

test("FUG-230: one tab stop, arrow keys move, Left and Right fold and unfold, Home and End jump", async ({ page }) => {
  await open(page, "light");
  await expect(tree(page).locator('[role="treeitem"][tabindex="0"]')).toHaveCount(1);

  await item(page, /^Branch main/).focus();
  const focused = () =>
    page.evaluate(() =>
      (globalThis as unknown as { document: { activeElement: { getAttribute(n: string): string | null } | null } }).document.activeElement?.getAttribute(
        "data-tree-key",
      ),
    );
  await page.keyboard.press("ArrowDown");
  expect(await focused()).toBe("l:tree-lead");
  await page.keyboard.press("ArrowRight");
  expect(await focused()).toBe("s:tree-architect");
  await page.keyboard.press("ArrowLeft");
  expect(await focused()).toBe("l:tree-lead");
  await page.keyboard.press("ArrowLeft");
  await expect(item(page, /team lead lead/)).toHaveAttribute("aria-expanded", "false");
  await page.keyboard.press("ArrowDown");
  expect(await focused()).toBe("s:tree-lone");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowRight");
  await expect(item(page, /team lead lead/)).toHaveAttribute("aria-expanded", "true");
  await page.keyboard.press("End");
  expect(await focused()).toBe("s:tree-login");
  await page.keyboard.press("Home");
  expect(await focused()).toBe("b:main");
  await page.keyboard.press("ArrowLeft");
  await expect(item(page, /^Branch main/)).toHaveAttribute("aria-expanded", "false");
  await expect(items(page)).toHaveCount(3);

  // Still one tab stop, and it follows the focus; Tab leaves the tree.
  await expect(tree(page).locator('[role="treeitem"][tabindex="0"]')).toHaveCount(1);
  await page.keyboard.press("Tab");
  expect(await focused()).not.toBe("b:main");
});

test("FUG-230: Enter opens a session in the slot and a filter finds a session by role or branch", async ({ page }) => {
  await open(page, "light");
  await item(page, /^tester, team member/).focus();
  await page.keyboard.press("Enter");
  await expect(item(page, /^tester, team member/)).toHaveAttribute("aria-selected", "true");
  await expect(item(page, /^tester, team member/)).toHaveAttribute("aria-current", "true");

  await sidebar(page).getByPlaceholder("Filter sessions...").fill("feature/login");
  await expect(items(page)).toHaveCount(2);
  await sidebar(page).getByPlaceholder("Filter sessions...").fill("architect");
  await expect(item(page, /^architect, team member/)).toBeVisible();
});

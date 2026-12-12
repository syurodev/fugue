import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-220: under a workspace folder that is not a repository, "Add agent" and
// every task offer a repository picker, and the card blocks approval with a
// hint until each agent has one. Golden shots in both themes: the blocked card
// the open searchable list, and the card ready to approve.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

for (const theme of ["light", "dark"] as const) {
  test(`team proposal repository picker blocks approval until a repository is chosen (${theme})`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 1240 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });

    await page.goto(`${server.url}/?team-preview=1&scene=proposal-repo-picker&theme=${theme}`, { waitUntil: "networkidle" });
    await page.evaluate(async () => {
      await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
    });
    await expect(page.locator('[data-part="proposal-tree"]')).toBeVisible();

    const node = (task: string) => page.locator(`[data-part="proposal-node"][data-task="${task}"]`);
    const approve = page.getByRole("button", { name: /^Approve/ });
    await expect(node("lead").locator('[data-part="proposal-node-repo-picker"]')).toHaveCount(0);
    await expect(node("backend").getByRole("combobox", { name: "Repository" })).toContainText("fsap-audit-service");
    await expect(node("frontend").locator('[data-part="proposal-node-repo-hint"]')).toBeVisible();
    await expect(page.locator('[data-part="proposal-repo-block"]')).toContainText("Choose a repository for 1 agent before approving");
    await expect(approve).toBeDisabled();

    await page.getByRole("button", { name: "Add an agent" }).click();
    const add = page.locator('[data-part="proposal-add"]');
    await add.getByRole("combobox", { name: "Role for new task" }).click();
    await page.getByRole("option", { name: "backend", exact: true }).click();
    await add.getByLabel("New task goal").fill("Add audit events to the policy service");
    await expect(add.getByRole("button", { name: "Add task" })).toBeDisabled();
    await expect(add.getByRole("combobox", { name: "Repository for new task" })).toBeVisible();
    await expect(add.getByText("The workspace folder is not a repository")).toBeVisible();

    const blocked = path.join(SHOTS_DIR, `fug220-proposal-repo-picker-blocked-${theme}.png`);
    await page.screenshot({ path: blocked });
    expect(fs.statSync(blocked).size).toBeGreaterThan(10_000);

    await add.getByRole("combobox", { name: "Repository for new task" }).click();
    await page.getByRole("option", { name: "fsap-policy-service", exact: true }).click();
    await add.getByRole("button", { name: "Add task" }).click();
    const added = page.getByRole("list", { name: "Added agents" });
    await expect(added.getByText("fsap-policy-service")).toBeVisible();
    await expect(approve).toBeDisabled();

    await node("frontend").getByRole("combobox", { name: "Repository" }).click();
    await expect(page.getByRole("option")).toHaveCount(54);
    await page.getByPlaceholder("Search 54 repositories").fill("console");
    await expect(page.getByRole("option")).toHaveCount(1);
    // The popup fades in; the golden is taken once it is opaque.
    await expect(page.locator('[data-slot="command"]').locator('xpath=ancestor::*[contains(@class,"shadow-float")][1]')).toHaveCSS("opacity", "1");
    const search = path.join(SHOTS_DIR, `fug220-proposal-repo-picker-search-${theme}.png`);
    await page.screenshot({ path: search });
    expect(fs.statSync(search).size).toBeGreaterThan(10_000);
    await page.getByRole("option", { name: "fsap-console-web", exact: true }).click();
    await expect(node("frontend").locator('[data-part="proposal-node-repo-hint"]')).toHaveCount(0);
    await expect(page.locator('[data-part="proposal-repo-block"]')).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Approve with edits" })).toBeEnabled();

    const ready = path.join(SHOTS_DIR, `fug220-proposal-repo-picker-ready-${theme}.png`);
    await page.screenshot({ path: ready });
    expect(fs.statSync(ready).size).toBeGreaterThan(10_000);

    expect(errors).toEqual([]);
    await context.close();
  });
}

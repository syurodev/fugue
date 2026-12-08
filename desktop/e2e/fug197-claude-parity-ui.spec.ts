import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-197: Claude parity UI controls (live ModelChip, ContextUsagePill, McpStatusChip, subagent nesting & task controls) in light and dark themes.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

async function open(page: Page, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 960 });
  await page.goto(`${server.url}/?session-preview=claude-parity&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

for (const mode of ["light", "dark"] as const) {
  test(`FUG-197 ${mode}: live model switch, context usage popover, MCP popover, and subagent/task controls`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, mode);

    // 1. Subagent nesting, tally badge, Background/Stop task controls, and queued Cancel button.
    await expect(page.getByText("2 steps", { exact: true })).toBeVisible();
    await expect(page.getByText("2 nested actions")).toBeVisible();
    await expect(page.getByText("vendor_controls.go").first()).toBeVisible();
    const taskControls = page.locator('[data-part="task-controls"]');
    await expect(taskControls.getByRole("button", { name: "Send task to background" })).toBeVisible();
    await expect(taskControls.getByRole("button", { name: "Stop task" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Cancel queued prompt" })).toBeVisible();

    // Test Background, Stop, and Cancel RPC triggers.
    await taskControls.getByRole("button", { name: "Send task to background" }).click();
    await taskControls.getByRole("button", { name: "Stop task" }).click();
    await page.getByRole("button", { name: "Cancel queued prompt" }).click();

    // 2. Live ModelChip unlock on active Claude session.
    const chipRow = page.locator('[data-part="composer-chip-row"]');
    const modelChip = chipRow.getByRole("button", { name: /claude-sonnet-4-6/ });
    await expect(modelChip).toBeEnabled();
    await modelChip.click();
    await page.getByRole("button", { name: "claude-opus-4-7" }).click();
    await expect(chipRow).toContainText("claude-opus-4-7");

    // 3. MCP server popover: connected / needs-auth / disabled, Toggle, Reconnect, OAuth Sign-in + callback.
    const mcpChip = page.locator('[data-part="mcp-status-chip"]');
    await expect(mcpChip).toContainText("MCP");
    await expect(mcpChip).toContainText("1/3");
    await mcpChip.click();
    const mcpPopover = page.locator('[data-part="mcp-status-popover"]');
    await expect(mcpPopover).toBeVisible();
    await expect(mcpPopover.getByText("filesystem").first()).toBeVisible();
    await expect(mcpPopover.getByText("Sign-in required")).toBeVisible();
    await expect(mcpPopover.getByRole("switch", { name: "Enable github" })).toBeVisible();

    // Reconnect lives in the connected row's menu; Disabled starts collapsed.
    await mcpPopover.getByRole("button", { name: "More actions for filesystem" }).click();
    await page.getByRole("menuitem", { name: "Reconnect" }).click();
    await mcpPopover.getByRole("button", { name: /Disabled · 1/ }).click();
    await mcpPopover.getByRole("switch", { name: "Enable postgres" }).click();

    // Sign in to github: the paste step opens in a dialog; submitting clears it.
    await mcpPopover.getByRole("button", { name: "Sign in to github" }).click();
    const callbackInput = page.getByPlaceholder("Paste OAuth callback URL");
    await expect(callbackInput).toBeVisible();
    await callbackInput.fill("https://localhost/callback?code=preview-secret");
    await page.getByRole("button", { name: "Submit" }).click();
    await expect(callbackInput).toBeHidden();
    await page.locator('[data-part="mcp-status-chip"]').click();
    await expect(mcpPopover).toBeVisible();

    // Close MCP popover before opening Context usage popover for the final screenshot.
    await page.keyboard.press("Escape");
    await expect(mcpPopover).toBeHidden();

    // 4. Context window usage pill & popover with segmented Progress bar & categories.
    const ctxPill = page.locator('[data-part="context-usage-pill"]');
    // The numbers roll (FUG-226), so their digit stacks are not one readable string: read the pill label and title.
    await expect(ctxPill).toHaveAttribute("aria-label", "Context usage 42%");
    await ctxPill.click();
    const ctxPopover = page.locator('[data-part="context-usage-popover"]');
    await expect(ctxPopover).toBeVisible();
    await expect(ctxPopover.getByText("Context window")).toBeVisible();
    await expect(ctxPill).toHaveAttribute("title", "Context window: 84,000 / 200,000 tokens (42%)");
    await expect(ctxPopover.getByText("System prompt")).toBeVisible();
    await expect(ctxPopover.getByText("MCP tools")).toBeVisible();
    await expect(ctxPopover.getByText("deferred")).toBeVisible();
    await expect(ctxPopover.getByText("Auto-compact at")).toBeVisible();

    await settle(page);
    await page.screenshot({ path: path.join(SHOTS_DIR, `fug197-claude-parity-${mode}.png`) });
    expect(errors).toEqual([]);
  });
}

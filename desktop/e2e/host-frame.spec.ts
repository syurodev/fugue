import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";

// FUG-162: the app frame reads its workspaces, sessions and layout from the host. The page is the real frame
// (HostFrame) over the in-page preview host, under the strict CSP.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

type FrameHost = {
  starts(): number;
  addSession(init: object): void;
  setSessionState(id: string, state: string): void;
  removeSession(id: string): void;
};
const host = <T>(page: Page, run: (h: FrameHost) => T) => page.evaluate(`(${run.toString()})(globalThis.__fugueFrameHost)`) as Promise<T>;

function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

async function open(page: Page, query = "", zoom = 100, mode = "light") {
  await page.setViewportSize({ width: Math.round(1280 / (zoom / 100)), height: Math.round(900 / (zoom / 100)) });
  await page.goto(`${server.url}/?app-host=1&theme=${mode}${query}`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("app-sidebar")).toBeVisible();
}

const sidebar = (page: Page) => page.getByTestId("app-sidebar");
const items = (page: Page) => sidebar(page).locator('[data-part="sidebar-item"]');
const slots = (page: Page) => page.locator('[data-part="slot-host"]');
const shot = async (page: Page, name: string) => {
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
};

/** The layout the preview host holds, as the app wrote it. */
const savedLayout = (page: Page) =>
  page.evaluate(() => {
    const raw = globalThis.localStorage.getItem("fugue-preview-appstate");
    const windows = raw ? (JSON.parse(raw) as { layout: string }[]) : [];
    return windows.map((w) => w.layout);
  });

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => globalThis.localStorage.getItem("fugue-preview-keep") ?? globalThis.localStorage.removeItem("fugue-preview-appstate"));
});

for (const mode of ["light", "dark"] as const) {
  for (const zoom of [100, 125]) {
    test(`FUG-162 ${mode} ${zoom}%: the sidebar lists the host's workspaces and sessions with their real status`, async ({ page }) => {
      const errors = watchErrors(page);
      await open(page, "", zoom, mode);
      await expect(sidebar(page).getByText("fugue", { exact: true })).toBeVisible();
      await expect(sidebar(page).getByText("base-doc", { exact: true })).toBeVisible();
      await expect(items(page)).toHaveCount(2);
      // The host says s1 is running, and a request of s1 is pending: the sidebar says it needs the user. s0's state is unknown to the frame: ready.
      const claude = items(page).filter({ hasText: "Claude · desktop" });
      await expect(claude).toContainText("needs you");
      await expect(claude).toContainText("1 request");
      await expect(items(page).filter({ hasText: "Codex · core" })).toContainText("ready");
      // Newest activity first.
      await expect(items(page).first()).toContainText("Claude · desktop");
      await expect(sidebar(page).getByText("No sessions yet")).toBeVisible();
      await expect(page.getByTestId("draft-empty-state")).toBeVisible();
      await shot(page, `fug162-sidebar-${mode}-${zoom}`);
      expect(errors).toEqual([]);
    });
  }
}

test("FUG-162: clicking a session opens its own transcript, and clicking it again only focuses it", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page);
  await expect(slots(page)).toHaveCount(2);
  await items(page).filter({ hasText: "Claude · desktop" }).click();
  await expect(page.getByText("(session s1)")).toBeVisible();
  await expect(slots(page)).toHaveCount(2);

  // Focus moves to the other slot, then the same session is clicked again: no new slot, focus returns.
  await page.getByTestId("slot-slot-2").click();
  await expect(page.getByTestId("slot-slot-2")).toHaveAttribute("data-slot-active", "true");
  await items(page).filter({ hasText: "Claude · desktop" }).click();
  await expect(slots(page)).toHaveCount(2);
  await expect(page.getByTestId("slot-slot-1")).toHaveAttribute("data-slot-active", "true");
  await expect(page.getByText("(session s1)")).toHaveCount(1);

  // Another session replaces the active slot's content.
  await items(page).filter({ hasText: "Codex · core" }).click();
  await expect(page.getByText("(session s0)")).toBeVisible();
  await expect(page.getByText("(session s1)")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("FUG-162: Ctrl-click opens a session beside the others", async ({ page }) => {
  await open(page);
  await items(page).filter({ hasText: "Claude · desktop" }).click();
  await items(page)
    .filter({ hasText: "Codex · core" })
    .click({ modifiers: ["Control"] });
  await expect(page.getByText("(session s1)")).toBeVisible();
  await expect(page.getByText("(session s0)")).toBeVisible();
  await expect(slots(page)).toHaveCount(3);
});

test("FUG-162: New session opens a draft, a workspace row locks the workspace, and the first send adds the session to the sidebar", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page);
  await items(page).filter({ hasText: "Claude · desktop" }).click();
  await expect(page.getByText("(session s1)")).toBeVisible();

  // From the header button: a draft, no RPC.
  await sidebar(page).getByRole("button", { name: "New session", exact: true }).first().click();
  await expect(page.getByTestId("draft-empty-state")).toBeVisible();
  expect(await host(page, (h) => h.starts())).toBe(0);

  // From a workspace row: the draft is locked to that workspace.
  // The + opens when the workspace row is hovered or focused (FUG-199).
  await sidebar(page).getByRole("button", { name: "base-doc" }).first().hover();
  await sidebar(page).getByRole("button", { name: "New session in base-doc" }).click();
  await expect(page.locator('[data-part="composer-chip-row"]')).toContainText("base-doc");

  // The first send starts the session; it turns into a real one and shows on the sidebar through the host's event.
  await expect(items(page)).toHaveCount(2);
  await page.getByPlaceholder("Message Fugue, / for commands").fill("hello");
  await page.getByPlaceholder("Message Fugue, / for commands").press("Enter");
  await expect(items(page)).toHaveCount(3);
  expect(await host(page, (h) => h.starts())).toBe(1);
  await expect(page.getByTestId("draft-empty-state")).toHaveCount(0);
  await expect(page.getByText("(session preview-started)")).toBeVisible();
  expect(errors).toEqual([]);
});

test("FUG-162: the sidebar follows the host's events without a reload", async ({ page }) => {
  await open(page);
  await expect(items(page)).toHaveCount(2);

  await host(page, (h) =>
    h.addSession({ sessionId: "s9", vendor: 2, state: "ready", workspaceId: "ws2", rootName: "docs", model: "m", updatedAt: new Date().toISOString() }),
  );
  await expect(items(page)).toHaveCount(3);
  await expect(items(page).filter({ hasText: "Codex · docs" })).toContainText("ready");

  await host(page, (h) => h.setSessionState("s9", "running"));
  await expect(items(page).filter({ hasText: "Codex · docs" })).toContainText("running");

  await host(page, (h) => h.removeSession("s9"));
  await expect(items(page)).toHaveCount(2);
});

test("FUG-162: no workspace shows an empty state, not a blank sidebar", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page, "&scenario=empty");
  await expect(page.getByTestId("sidebar-no-workspaces")).toBeVisible();
  await expect(items(page)).toHaveCount(0);
  await shot(page, "fug162-sidebar-empty-light-100");
  expect(errors).toEqual([]);
});

test("FUG-162: the layout comes back after a reload, and a draft does not", async ({ page }) => {
  const errors = watchErrors(page);
  await open(page);
  await page.evaluate(() => globalThis.localStorage.setItem("fugue-preview-keep", "1"));
  await items(page).filter({ hasText: "Claude · desktop" }).click();
  await items(page)
    .filter({ hasText: "Codex · core" })
    .click({ modifiers: ["Control"] });
  await expect(slots(page)).toHaveCount(3);
  // A draft in the third slot's place must not be saved.
  await page.getByTestId("slot-slot-2").click();
  await sidebar(page).getByRole("button", { name: "New session", exact: true }).first().click();
  await expect(page.getByTestId("draft-empty-state")).toBeVisible();
  await expect.poll(async () => (await savedLayout(page)).join("")).toContain("s0");
  await expect.poll(async () => (await savedLayout(page)).join("")).not.toContain('workspace_id":""');

  await page.reload({ waitUntil: "networkidle" });
  await expect(sidebar(page)).toBeVisible();
  await expect(slots(page)).toHaveCount(3);
  await expect(page.getByText("(session s1)")).toBeVisible();
  await expect(page.getByText("(session s0)")).toBeVisible();
  // The slot that held the draft is empty after the restart.
  await expect(page.getByTestId("draft-empty-state")).toHaveCount(0);
  await expect(page.getByTestId("empty-slot-state")).toBeVisible();
  expect(errors).toEqual([]);
});

test("FUG-162: a layout the app cannot read starts the default, without a crash", async ({ page }) => {
  const errors = watchErrors(page);
  await page.addInitScript(() => {
    globalThis.localStorage.setItem("fugue-preview-keep", "1");
    globalThis.localStorage.setItem(
      "fugue-preview-appstate",
      JSON.stringify([{ windowId: "7d4c1c1e-2b4a-4a39-9a0e-3a5d3d0f6a11", revision: 1, layout: '{"schema_version":99,"columns":"?"}', updatedAtMs: 1 }]),
    );
  });
  await open(page);
  await expect(page.getByTestId("draft-empty-state")).toBeVisible();
  await expect(slots(page)).toHaveCount(2);
  expect(errors).toEqual([]);
});

import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { CONTENT_SECURITY_POLICY, mimeOf } from "../src/main/appProtocol";

const DESKTOP_DIR = fs.existsSync(path.join(process.cwd(), "out", "renderer")) ? process.cwd() : path.resolve(process.cwd(), "desktop");
const E2E_DIR = path.join(DESKTOP_DIR, "e2e");
const RENDERER_DIR = path.join(DESKTOP_DIR, "out", "renderer");
const SHOTS_DIR = path.join(E2E_DIR, "shots");

function startRendererServer(): Promise<{ url: string; close: () => Promise<void> }> {
  return new Promise((resolve, reject) => {
    const server = http.createServer((req, res) => {
      const reqUrl = new URL(req.url ?? "/", "http://127.0.0.1");
      const relPath = reqUrl.pathname === "/" ? "/index.html" : reqUrl.pathname;
      const target = path.resolve(RENDERER_DIR, `.${relPath}`);
      if (!target.startsWith(RENDERER_DIR + path.sep) || !fs.existsSync(target) || !fs.statSync(target).isFile()) {
        res.writeHead(404);
        res.end("Not found");
        return;
      }
      res.writeHead(200, {
        "Content-Type": mimeOf(target),
        "Content-Security-Policy": CONTENT_SECURITY_POLICY,
      });
      fs.createReadStream(target).pipe(res);
    });
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      if (!addr || typeof addr === "string") {
        reject(new Error("failed to bind server address"));
        return;
      }
      resolve({
        url: `http://127.0.0.1:${addr.port}`,
        close: () => new Promise<void>((done) => server.close(() => done())),
      });
    });
  });
}

async function fireWindowEvent(page: Page, type: "focus" | "blur"): Promise<void> {
  await page.evaluate((t) => {
    const g = globalThis as unknown as { dispatchEvent(event: unknown): boolean; Event: new (type: string) => unknown };
    g.dispatchEvent(new g.Event(t));
  }, type);
}

test.describe("App Frame under strict Electron CSP (FUG-142)", () => {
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

  for (const mode of ["light", "dark"] as const) {
    test(`renders ${mode} App Frame with rail, sidebar, 2-up slot grid, custom title bar and zero CSP errors`, async ({ page }) => {
      const errors: string[] = [];
      page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
      page.on("console", (msg) => {
        if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
      });

      interface FontFaceLike {
        status: string;
        family: string;
      }

      interface DocumentLike {
        fonts: Iterable<FontFaceLike> & { ready: Promise<unknown> };
      }

      await page.goto(`${server.url}/?app-frame=1&theme=${mode}&platform=linux`, { waitUntil: "networkidle" });
      await page.evaluate(async () => {
        const doc = (globalThis as unknown as { document: DocumentLike }).document;
        await doc.fonts.ready;
      });

      await expect(page.locator("html")).toHaveAttribute("data-theme", mode);
      await expect(page.getByTestId("app-titlebar")).toBeVisible();
      await expect(page.getByTestId("linux-window-controls")).toBeVisible();
      await expect(page.getByTestId("app-left-rail")).toBeVisible();
      await expect(page.getByTestId("app-sidebar")).toBeVisible();
      await expect(page.getByTestId("slot-grid")).toHaveAttribute("data-preset", "2-up");
      await expect(page.getByTestId("slot-slot-1")).toHaveAttribute("data-slot-active", "true");

      // Guarantee symmetric ~12px right padding inside SidebarShell (no Base UI table overflow).
      const sidebarBox = await page.getByTestId("app-sidebar").boundingBox();
      const activeItemBox = await page.getByTestId("app-sidebar").locator('[data-part="sidebar-item"][aria-current="true"]').boundingBox();
      expect(sidebarBox).not.toBeNull();
      expect(activeItemBox).not.toBeNull();
      if (sidebarBox && activeItemBox) {
        expect(activeItemBox.x - sidebarBox.x).toBeGreaterThanOrEqual(10);
        expect(activeItemBox.x + activeItemBox.width).toBeLessThanOrEqual(sidebarBox.x + sidebarBox.width - 10);
      }

      const loadedFamilies = await page.evaluate(() => {
        const doc = (globalThis as unknown as { document: DocumentLike }).document;
        return Array.from(doc.fonts)
          .filter((f) => f.status === "loaded")
          .map((f) => f.family.replaceAll('"', ""));
      });
      expect(loadedFamilies).toContain("Inter");
      expect(loadedFamilies).toContain("JetBrains Mono");

      const shotPath = path.join(SHOTS_DIR, `app-frame-${mode}.png`);
      await page.screenshot({ path: shotPath, fullPage: false });
      expect(fs.statSync(shotPath).size).toBeGreaterThan(10_000);
      expect(errors).toEqual([]);
    });
  }

  test("verifies macOS inset title bar, sidebar collapse, slot focus, presets, and empty slot state", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
    });

    await page.goto(`${server.url}/?app-frame=1&theme=light&platform=darwin`, { waitUntil: "networkidle" });

    // macOS keeps native traffic-light safe inset and omits Linux CSD controls.
    await expect(page.getByTestId("app-titlebar")).toHaveAttribute("data-platform", "darwin");
    await expect(page.getByTestId("linux-window-controls")).toHaveCount(0);

    // Filter sessions in sidebar.
    await page.getByPlaceholder("Filter sessions...").fill("Codex");
    await expect(page.getByText("Codex · Window IPC")).toBeVisible();
    await page.getByRole("button", { name: "Clear search" }).click();

    // Collapse and restore sidebar from the title bar toggle (the sidebar header has no duplicate).
    await expect(page.getByRole("button", { name: "Collapse sidebar" })).toHaveCount(0);
    await page.getByTestId("app-titlebar").getByRole("button", { name: "Hide sidebar", exact: true }).click();
    await expect(page.getByTestId("app-sidebar")).toHaveCount(0);
    await page.getByTestId("app-titlebar").getByRole("button", { name: "Show sidebar", exact: true }).click();
    await expect(page.getByTestId("app-sidebar")).toBeVisible();

    // Focus second slot by clicking it.
    await page.getByTestId("slot-slot-2").click();
    await expect(page.getByTestId("slot-slot-2")).toHaveAttribute("data-slot-active", "true");

    // Switch to 2x2 preset via Arrange layout menu.
    await page.getByRole("button", { name: "Arrange layout" }).click();
    await page.getByRole("menuitem", { name: /2×2/ }).click();
    await expect(page.getByTestId("slot-grid")).toHaveAttribute("data-preset", "2x2");

    // Switch to 1-up and clear the remaining slot to verify empty slot state.
    await page.getByRole("button", { name: "Arrange layout" }).click();
    await page.getByRole("menuitem", { name: /1-up/ }).click();
    await expect(page.getByTestId("slot-grid")).toHaveAttribute("data-preset", "1-up");
    await page.getByRole("button", { name: /Clear/ }).click();
    await expect(page.getByTestId("empty-slot-state")).toBeVisible();

    expect(errors).toEqual([]);
  });

  test("maximize keeps the other slots mounted but hidden and inert, and focus-in activates a slot", async ({ page }) => {
    await page.goto(`${server.url}/?app-frame=1&theme=light&platform=linux`, { waitUntil: "networkidle" });
    const first = page.getByTestId("slot-slot-1");
    const second = page.getByTestId("slot-slot-2");

    await page
      .getByRole("button", { name: /^Maximize Claude/ })
      .first()
      .click();
    await expect(page.getByTestId("slot-grid")).toHaveAttribute("data-preset", "maximized");
    await expect(first).toBeVisible();
    await expect(second).toBeHidden();
    await expect(second).toHaveCount(1);
    await expect(page.locator('[data-part="slot-host"][inert]')).toHaveCount(1);

    await page.getByRole("button", { name: /^Restore / }).click();
    await expect(second).toBeVisible();
    // Scoped to the slots: rolling numbers (NumberFlow) mark their hidden digits inert inside an open shadow root, which a bare CSS locator pierces.
    await expect(page.locator('[data-part="slot-host"][inert]')).toHaveCount(0);

    await second.getByRole("button", { name: /^Arrange / }).focus();
    await expect(second).toHaveAttribute("data-slot-active", "true");
  });

  test("chrome has one New window button, no theme toggle, and platform-aware shortcut hints", async ({ page }) => {
    await page.goto(`${server.url}/?app-frame=1&theme=light&platform=linux`, { waitUntil: "networkidle" });
    await expect(page.getByRole("button", { name: /Switch to (light|dark) theme/ })).toHaveCount(0);
    await expect(page.getByRole("button", { name: "New window", exact: true })).toHaveCount(1);
    await expect(page.getByTestId("app-titlebar").getByRole("button", { name: "New window", exact: true })).toHaveCount(1);
    await expect(page.getByTestId("app-left-rail").getByRole("button", { name: "New window" })).toHaveCount(0);
    await expect(page.getByTestId("app-left-rail").getByRole("button", { name: "Settings" })).toHaveCount(1);

    await page.getByTestId("app-titlebar").getByRole("button", { name: "Hide sidebar", exact: true }).hover();
    await expect(page.getByText("Ctrl+B", { exact: true })).toBeVisible();

    await page.goto(`${server.url}/?app-frame=1&theme=light&platform=darwin`, { waitUntil: "networkidle" });
    await page.getByTestId("app-titlebar").getByRole("button", { name: "Hide sidebar", exact: true }).hover();
    await expect(page.getByText("⌘B", { exact: true })).toBeVisible();
    await page.getByTestId("app-left-rail").getByRole("button", { name: "Settings" }).hover();
    await expect(page.getByText("⌘,", { exact: true })).toBeVisible();
  });

  test("dims the title bar while the window is in the background", async ({ page }) => {
    await page.goto(`${server.url}/?app-frame=1&theme=light&platform=darwin`, { waitUntil: "networkidle" });
    const bar = page.getByTestId("app-titlebar");
    await fireWindowEvent(page, "focus");
    await expect(bar).toHaveAttribute("data-window-active", "true");
    await fireWindowEvent(page, "blur");
    await expect(bar).toHaveAttribute("data-window-active", "false");
    await expect(bar.locator("> *").first()).toHaveCSS("opacity", "0.5");
    await fireWindowEvent(page, "focus");
    await expect(bar).toHaveAttribute("data-window-active", "true");
  });

  test("native menu commands run the same handlers as the in-app controls", async ({ page }) => {
    await page.addInitScript(() => {
      const w = globalThis as unknown as { fugue: unknown; __menu: (command: unknown) => void };
      w.fugue = {
        requestPort: () => undefined,
        menuCommands: {
          onCommand: (listener: (command: unknown) => void) => {
            w.__menu = listener;
            return () => undefined;
          },
        },
      };
    });
    await page.goto(`${server.url}/?app-frame=1&theme=light&platform=darwin`, { waitUntil: "networkidle" });
    const send = (command: unknown) => page.evaluate((c) => (globalThis as unknown as { __menu: (c: unknown) => void }).__menu(c), command);

    await send({ type: "toggle-sidebar" });
    await expect(page.getByTestId("app-sidebar")).toHaveCount(0);
    await send({ type: "toggle-sidebar" });
    await expect(page.getByTestId("app-sidebar")).toBeVisible();

    await send({ type: "layout-preset", preset: "1-up" });
    await expect(page.getByTestId("slot-grid")).toHaveAttribute("data-preset", "1-up");
    await send({ type: "layout-preset", preset: "2x2" });
    await expect(page.getByTestId("slot-grid")).toHaveAttribute("data-preset", "2x2");

    await send({ type: "close-slot" });
    await expect(page.getByTestId("slot-grid")).not.toHaveAttribute("data-preset", "2x2");

    await send({ type: "new-session" });
    await expect(page.getByTestId("slot-grid").getByText("New session").first()).toBeVisible();

    await send({ type: "open-settings" });
    await expect(page.getByTestId("app-left-rail").getByRole("button", { name: "Settings" })).toHaveAttribute("aria-pressed", "true");
  });
});

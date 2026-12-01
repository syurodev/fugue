import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { expect, test } from "@playwright/test";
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

test.describe("UI kit showcase under strict Electron CSP", () => {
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
    test(`renders ${mode} theme showcase, loads bundled fonts with zero CSP errors, and captures golden screenshot`, async ({ page }) => {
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

      await page.goto(`${server.url}/?showcase=1&theme=${mode}`, { waitUntil: "networkidle" });
      await page.evaluate(async () => {
        const doc = (globalThis as unknown as { document: DocumentLike }).document;
        await doc.fonts.ready;
      });

      await expect(page.getByRole("heading", { name: "Fugue UI Kit" })).toBeVisible();
      await expect(page.locator("html")).toHaveAttribute("data-theme", mode);

      const loadedFamilies = await page.evaluate(() => {
        const doc = (globalThis as unknown as { document: DocumentLike }).document;
        return Array.from(doc.fonts)
          .filter((f) => f.status === "loaded")
          .map((f) => f.family.replaceAll('"', ""));
      });
      expect(loadedFamilies).toContain("Inter");
      expect(loadedFamilies).toContain("JetBrains Mono");

      const shotPath = path.join(SHOTS_DIR, `kit-showcase-${mode}.png`);
      await page.screenshot({ path: shotPath, fullPage: true });
      expect(fs.statSync(shotPath).size).toBeGreaterThan(10_000);
      expect(errors).toEqual([]);
    });
  }

  test("verifies interactive Base UI components (Dialog, Menu, Popover, Select, Tabs, TextField)", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));

    await page.goto(`${server.url}/?showcase=1&theme=light`, { waitUntil: "networkidle" });

    // Select interaction
    await page.getByRole("combobox", { name: "Default model" }).click();
    await page.getByRole("option", { name: "GPT-5" }).click();
    await expect(page.getByRole("combobox", { name: "Default model" })).toContainText("GPT-5");

    // Menu interaction
    await page.getByRole("button", { name: "Open Menu" }).click();
    await expect(page.getByRole("menu")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("menu")).toBeHidden();

    // Popover interaction
    await page.getByRole("button", { name: "Open Popover" }).click();
    await expect(page.getByRole("dialog", { name: "Continuation Budget" })).toBeVisible();
    await page.getByRole("button", { name: "Apply" }).click();
    await expect(page.getByRole("dialog", { name: "Continuation Budget" })).toBeHidden();

    // Dialog interaction
    await page.getByRole("button", { name: "Form Dialog" }).click();
    await expect(page.getByRole("dialog", { name: "Edit Workspace" })).toBeVisible();
    await page.getByRole("button", { name: "Save changes" }).click();
    await expect(page.getByRole("dialog", { name: "Edit Workspace" })).toBeHidden();

    // Tabs keyboard/click interaction
    await page.getByRole("tab", { name: /Tokens/ }).click();
    await expect(page.getByText("All color and dimension tokens resolve from CSS custom properties.")).toBeVisible();

    expect(errors).toEqual([]);
  });
});

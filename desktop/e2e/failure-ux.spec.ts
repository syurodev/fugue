// Playwright E2E spec for Failure UX (FUG-149, DA-E05, desktop-app §6, activation §3).
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { expect, test } from "@playwright/test";
import { startRendererServer } from "./rendererServer";

const SHOTS_DIR = resolve(__dirname, "shots");

let server: Awaited<ReturnType<typeof startRendererServer>>;

test.beforeAll(async () => {
  mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server.close();
});

test.describe("Failure UX (FUG-149, DA-E05)", () => {
  test("surfaces host down, incompatible, data_dir_in_use, and store_unsupported banners", async ({ page }) => {
    await page.goto(`${server.url}/?failure-preview&scenario=host-down`);
    await expect(page.getByTestId("failure-banner-host-disconnected")).toContainText("Connection to the Fugue core lost");
    await expect(page.getByTestId("failure-banner-host-disconnected")).toContainText("/home/user/.local/share/fugue");

    await page.goto(`${server.url}/?failure-preview&scenario=incompatible`);
    await expect(page.getByTestId("failure-banner-host-incompatible")).toContainText("versions do not match");

    await page.goto(`${server.url}/?failure-preview&scenario=data-dir-in-use`);
    await expect(page.getByTestId("failure-banner-host-data-dir-in-use")).toContainText("Another process holds the Fugue data directory");

    await page.goto(`${server.url}/?failure-preview&scenario=store-unsupported`);
    await expect(page.getByTestId("failure-banner-host-store-unsupported")).toContainText("newer Fugue version");
  });

  test("surfaces vendor CLI not installed and needs login with actionable Sign in", async ({ page }) => {
    await page.goto(`${server.url}/?failure-preview&scenario=vendor-missing`);
    await expect(page.getByTestId("failure-banner-vendor-not-installed")).toContainText("Claude CLI is not installed");

    await page.goto(`${server.url}/?failure-preview&scenario=vendor-login`);
    const loginBanner = page.getByTestId("failure-banner-vendor-needs-login");
    await expect(loginBanner).toContainText("Codex is not signed in");
    await loginBanner.getByRole("button", { name: "Sign in" }).click();
    await expect(page.getByTestId("failure-last-action")).toHaveText("action:open_accounts");
  });

  test("detached session card supports Resume, New session and Close", async ({ page }) => {
    await page.goto(`${server.url}/?failure-preview&scenario=detached`);
    await expect(page.getByTestId("stopped-session-banner")).toContainText("Session detached");

    await page.getByTestId("stopped-new-session-btn").click();
    await expect(page.getByTestId("detached-resolved")).toHaveText("new-session:sess-detached-1");

    await page.getByTestId("stopped-resume-btn").click();
    await expect(page.getByTestId("detached-resolved")).toHaveText("resumed:sess-detached-1");

    await page.getByTestId("stopped-close-btn").click();
    await expect(page.getByTestId("detached-resolved")).toHaveText("closed:sess-detached-1");
  });

  test("closed session card names why it closed and offers Resume and New session", async ({ page }) => {
    await page.goto(`${server.url}/?failure-preview&scenario=closed`);
    await expect(page.getByTestId("stopped-session-reason")).toHaveText("The vendor process exited on its own.");
    await expect(page.getByTestId("stopped-close-btn")).toHaveCount(0);
    await page.getByTestId("stopped-resume-btn").click();
    await expect(page.getByTestId("detached-resolved")).toHaveText("resumed:sess-closed-1");
  });

  test("a closed session that cannot resume says why and keeps only New session", async ({ page }) => {
    await page.goto(`${server.url}/?failure-preview&scenario=closed-no-resume`);
    await expect(page.getByTestId("stopped-session-reason")).toHaveText("You closed this session.");
    await expect(page.getByTestId("stopped-session-next")).toContainText(
      "has not reported a session id for this session, so it cannot be resumed. Start a new session.",
    );
    await expect(page.getByTestId("stopped-close-btn")).toHaveCount(0);
    await expect(page.getByTestId("stopped-resume-btn")).toHaveCount(0);
    await page.getByTestId("stopped-new-session-btn").click();
    await expect(page.getByTestId("detached-resolved")).toHaveText("new-session:sess-closed-2");
  });

  for (const theme of ["light", "dark"] as const) {
    for (const scenario of ["closed", "closed-no-resume"] as const) {
      test(`captures the ${scenario} banner in ${theme} (FUG-170)`, async ({ page }) => {
        await page.setViewportSize({ width: 1024, height: 360 });
        await page.goto(`${server.url}/?failure-preview&scenario=${scenario}&theme=${theme}`);
        await expect(page.getByTestId("stopped-session-banner")).toBeVisible();
        await page.screenshot({ path: resolve(SHOTS_DIR, `stopped-session-${scenario}-${theme}.png`), fullPage: true });
      });
    }
  }

  test("unknown task recovery card shows worktree state, diff, and Continue/Keep diff/Cancel", async ({ page }) => {
    await page.goto(`${server.url}/?failure-preview&scenario=unknown-task`);
    await expect(page.getByTestId("unknown-task-card-task-42")).toContainText("Uncommitted diff present");
    await expect(page.getByTestId("unknown-task-diff-task-42")).toContainText("ALTER TABLE sessions ADD COLUMN detached_at TEXT;");

    await page.getByTestId("unknown-task-continue-task-42").click();
    await expect(page.getByTestId("task-resolved")).toHaveText("continue:task-42");

    await page.getByTestId("unknown-task-keep-diff-task-42").click();
    await expect(page.getByTestId("task-resolved")).toHaveText("keep_diff:task-42");

    await page.getByTestId("unknown-task-cancel-task-42").click();
    await expect(page.getByTestId("task-resolved")).toHaveText("cancel:task-42");
  });

  test("paused account shows a human-readable reset time and vault locked names waiting sessions", async ({ page }) => {
    await page.goto(`${server.url}/?failure-preview&scenario=paused-vault`);
    await expect(page.getByTestId("failure-banner-vault-locked")).toContainText("2 sessions are waiting for unlock");
    await expect(page.getByTestId("failure-banner-account-paused-claude-work-sub")).toContainText("Resets: Dec 3, 2026, 4:00 AM (in 2d 3h)");
  });

  for (const theme of ["light", "dark"] as const) {
    for (const scale of [100, 125] as const) {
      test(`captures ${theme} ${scale}% screenshot (DA-E05)`, async ({ page }) => {
        await page.setViewportSize({ width: 1024, height: 800 });
        await page.goto(`${server.url}/?failure-preview&scenario=all&theme=${theme}&scale=${scale}`);
        await expect(page.getByTestId("failure-preview-root")).toBeVisible();
        await expect(page.getByTestId("stopped-session-banner")).toBeVisible();
        await expect(page.getByTestId("unknown-task-card-task-42")).toBeVisible();
        await page.screenshot({
          path: resolve(SHOTS_DIR, `failure-ux-${theme}-${scale}.png`),
          fullPage: true,
        });
      });
    }
  }
});

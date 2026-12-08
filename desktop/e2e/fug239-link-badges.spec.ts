import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-239: a bare link in the transcript is a badge with a short label; the full address is the title, the copied text and the link.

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

for (const mode of ["light", "dark"] as const) {
  test(`FUG-239 ${mode}: bare links are badges, labelled links and code keep their text`, async ({ page }) => {
    const problems: string[] = [];
    page.on("pageerror", (err) => problems.push(err.message));
    page.on("console", (msg) => {
      if (msg.type() === "error") problems.push(msg.text());
    });
    await page.setViewportSize({ width: 1000, height: 820 });
    await page.goto(`${server.url}/?session-preview=link-badges&theme=${mode}`, { waitUntil: "networkidle" });
    await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
    const md = page.locator('[data-part="markdown"]').first();
    const badges = md.locator('[data-part="link-badge"]');

    const expected: Record<string, string> = {
      "pull-request": "GalaxyFinX/non-prod-application-workload#11702",
      commit: "syurodev/fugue@abc1234",
      repository: "syurodev/fugue",
      linear: "FUG-239",
      jira: "KEY-12",
    };
    for (const [kind, label] of Object.entries(expected)) {
      await expect(md.locator(`[data-part="link-badge"][data-kind="${kind}"]`).first()).toHaveText(
        new RegExp(`^${label.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`),
      );
    }
    await expect(md.locator('[data-part="link-badge"][data-kind="issue"]').first()).toContainText("syurodev/fugue#12");
    await expect(md.locator('[data-part="link-badge"][data-kind="link"]').first()).toContainText("docs.example.com/…/setup");

    // Hover gives the full address; the link opens through the same path as any link.
    const pr = badges.first();
    await expect(pr).toHaveAttribute("title", "https://github.com/GalaxyFinX/non-prod-application-workload/pull/11702");
    await expect(pr).toHaveAttribute("href", "https://github.com/GalaxyFinX/non-prod-application-workload/pull/11702");
    await expect(pr).toHaveAttribute("target", "_blank");
    await expect(pr).toHaveAttribute("rel", "noopener noreferrer");

    // A labelled link keeps its text; addresses in code stay code.
    const labelled = md.locator("a", { hasText: "the PR description" });
    await expect(labelled).toHaveCount(1);
    await expect(labelled).not.toHaveAttribute("data-part", "link-badge");
    await expect(md.locator("code", { hasText: "curl https://github.com/o/r/pull/7" })).toBeVisible();
    await expect(md.locator('[data-slot="code-block"] a')).toHaveCount(0);

    // A long label truncates inside the badge, which stays on one line at the line height of its neighbours.
    const long = md.locator('[data-part="link-badge"][data-kind="link"]').last();
    const box = await long.boundingBox();
    expect(box?.height ?? 99).toBeLessThanOrEqual(26);
    expect(await long.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);

    // Selecting the text gives the full address, not the label.
    await pr.evaluate((el) => {
      const doc = el.ownerDocument;
      const range = doc.createRange();
      range.selectNodeContents(el);
      const sel = doc.defaultView?.getSelection();
      sel?.removeAllRanges();
      sel?.addRange(range);
    });
    const selected = await pr.evaluate((el) => el.ownerDocument.defaultView?.getSelection()?.toString() ?? "");
    expect(selected).toContain("https://github.com/GalaxyFinX/non-prod-application-workload/pull/11702");
    expect(selected).not.toContain("#11702");

    await pr.evaluate((el) => el.ownerDocument.defaultView?.getSelection()?.removeAllRanges());
    await shot(page, `fug239-link-badges-${mode}`);
    expect(problems).toEqual([]);
  });
}

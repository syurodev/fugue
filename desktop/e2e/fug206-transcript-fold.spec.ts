import fs from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-206: reasoning folds into the "Worked for…" group of its segment, and live transcript text shimmers.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

async function open(page: Page, scenario: string, mode: string): Promise<void> {
  await page.setViewportSize({ width: 1000, height: 760 });
  await page.goto(`${server.url}/?session-preview=${scenario}&theme=${mode}`, { waitUntil: "networkidle" });
  await expect(page.getByRole("log", { name: "Session transcript" })).toBeVisible();
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
}

const shot = (page: Page, name: string) => page.screenshot({ path: path.join(SHOTS_DIR, `fug206-${name}.png`) });

const titleStyle = (title: Locator) =>
  title.evaluate((el) => {
    const style = (
      globalThis as unknown as { getComputedStyle(e: unknown): { animationName: string; color: string; webkitTextFillColor: string } }
    ).getComputedStyle(el);
    return { animation: style.animationName, color: style.color, fill: style.webkitTextFillColor };
  });

for (const mode of ["light", "dark"] as const) {
  test(`FUG-206 ${mode}: a turn with empty thoughts reads as two Worked groups and two messages`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, "fold", mode);

    const groups = page.locator('[data-part="work-group"]');
    await expect(groups).toHaveCount(2);
    await expect(page.locator('[data-part="assistant-message"]')).toHaveCount(2);
    await expect(page.locator('[data-part="reasoning"]')).toHaveCount(0);
    await expect(groups.nth(0).getByRole("button", { name: /^Worked for/ })).toBeVisible();
    await expect(groups.nth(1).getByRole("button", { name: /^Worked for/ })).toBeVisible();
    await expect(page.locator('[data-slot="trace-title"]').first()).not.toHaveCSS("animation-name", "tw-shimmer");
    await shot(page, `folded-closed-${mode}`);

    await groups
      .nth(0)
      .getByRole("button", { name: /^Worked for/ })
      .click();
    await groups
      .nth(1)
      .getByRole("button", { name: /^Worked for/ })
      .click();
    // The thought with text opens from inside its group; the empty ones left nothing behind.
    await expect(groups.nth(0).locator('[data-part="reasoning"]')).toHaveCount(1);
    await expect(groups.nth(0).locator('[data-part="reasoning"]')).toContainText("Thought for 4s");
    await expect(groups.nth(1).getByRole("button", { name: /Ran 4 commands/ })).toBeVisible();
    // The groups open on a height transition and the list re-measures after it.
    await settle(page);
    await shot(page, `folded-open-${mode}`);
    expect(errors).toEqual([]);
  });

  test(`FUG-206 ${mode}: the running group header and the running trace title shimmer, and reduced motion shows plain text`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await open(page, "fold-running", mode);

    const group = page.locator('[data-part="work-group"]');
    await expect(group).toHaveAttribute("data-running", "true");
    await expect(page.locator('[data-part="reasoning"]')).toHaveCount(0);
    const header = group.locator('[data-slot="trace-title"]').first();
    await expect(header).toContainText("go test");
    expect(await titleStyle(header)).toMatchObject({ animation: "tw-shimmer", fill: "rgba(0, 0, 0, 0)" });
    // The finished rows above the running one stay plain.
    const rows = group.locator('[data-part="tool-row"]');
    await expect(rows).toHaveCount(3);
    const finished = await titleStyle(rows.first().locator('[data-slot="trace-title"]').first());
    expect(finished.animation).toBe("none");
    // The shimmer never touches the element's own colour: only the text fill goes transparent.
    expect((await titleStyle(header)).color).not.toBe("rgba(0, 0, 0, 0)");
    await shot(page, `running-${mode}`);

    await page.emulateMedia({ reducedMotion: "reduce" });
    const plain = await titleStyle(header);
    expect(plain.animation).toBe("none");
    expect(plain.fill).toBe(plain.color);
    expect(errors).toEqual([]);
  });
}

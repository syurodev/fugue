import fs from "node:fs";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { RENDERER_DIR, SHOTS_DIR, startRendererServer } from "./rendererServer";
import { settle } from "./settle";

// FUG-210 (WM-E08): the workspace Memory slot over the stateful preview host in
// src/renderer/preview/memoryPreview.tsx, under the strict CSP. The native file
// dialogs are replaced by the preload's two bridge functions: the spec queues
// the file the "user" picks and reads back what the slot asked to save.

let server: { url: string; close: () => Promise<void> };

test.beforeAll(async () => {
  if (!fs.existsSync(path.join(RENDERER_DIR, "index.html"))) throw new Error("out/renderer/index.html missing, run electron-vite build first");
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  server = await startRendererServer();
});

test.afterAll(async () => {
  await server?.close();
});

// Times are shown in the local zone; pinning it keeps the goldens the same on every machine.
test.use({ timezoneId: "UTC", locale: "en-US" });

type Control = { calls: string[]; failNext(method: string, publicCode: string): void; changeElsewhere(id: string, body: string): void; touchMemory(): void };
type Win = {
  __memoryPreview: Control;
  __saved: { name: string; text: string }[];
  __picks: { name: string; text: string }[];
};

const control = <T>(page: Page, run: (c: Control) => T) => page.evaluate(`(${run.toString()})(globalThis.__memoryPreview)`) as Promise<T>;
const calls = (page: Page) => page.evaluate(() => (globalThis as unknown as Win).__memoryPreview.calls.slice());
const saved = (page: Page) => page.evaluate(() => (globalThis as unknown as Win).__saved.slice());
const queuePick = (page: Page, name: string, text: string) =>
  page.evaluate(([n, t]) => (globalThis as unknown as Win).__picks.push({ name: n ?? "", text: t ?? "" }), [name, text]);

function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`console.error: ${msg.text()}`);
  });
  return errors;
}

async function open(page: Page, theme: "light" | "dark", seed = "") {
  await page.addInitScript(() => {
    const w = globalThis as unknown as Win & { fugue?: unknown };
    w.__saved = [];
    w.__picks = [];
    w.fugue = {
      saveMemoryFile: async (content: Uint8Array, name: string) => {
        w.__saved.push({ name, text: new TextDecoder().decode(content) });
        return name;
      },
      openMemoryFile: async () => {
        const pick = w.__picks.shift();
        return pick ? { name: pick.name, content: new TextEncoder().encode(pick.text) } : null;
      },
    };
  });
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${server.url}/?memory-preview=1&theme=${theme}${seed ? `&seed=${seed}` : ""}`, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    await (globalThis as unknown as { document: { fonts: { ready: Promise<unknown> } } }).document.fonts.ready;
  });
  await expect(page.getByTestId("app-sidebar")).toBeVisible();
}

async function shot(page: Page, name: string) {
  // Let the row and button color transitions (140 ms) settle, so the golden shows the end state.
  await settle(page);
  const file = path.join(SHOTS_DIR, `${name}.png`);
  await page.screenshot({ path: file });
  expect(fs.statSync(file).size).toBeGreaterThan(10_000);
}

const slot = (page: Page) => page.getByTestId("memory-slot");
const rows = (page: Page) => page.locator('[data-part="memory-row"]');
const row = (page: Page, label: string) => rows(page).filter({ hasText: label });
const ready = async (page: Page) => {
  await expect(slot(page)).toBeVisible();
  await expect(page.getByTestId("memory-counts")).not.toBeEmpty();
};
const detail = (page: Page) => page.locator('[data-part="memory-detail"]');

/** Opens the workspace's Memory slot from the row menu, then fills the window with it so both panes show. */
async function openMemory(page: Page, workspace = "fugue") {
  // The slot is maximized so both panes show; the header's counts and the panes are the callers' to wait for.
  await page.getByRole("button", { name: `${workspace} actions` }).click();
  await page.getByRole("menuitem", { name: "Memory" }).click();
  await expect(page.getByRole("region", { name: `Memory · ${workspace}` })).toBeVisible();
  await page.getByRole("button", { name: `Maximize Memory · ${workspace}` }).click();
}

for (const theme of ["light", "dark"] as const) {
  test.describe(`${theme} goldens (WM-E08)`, () => {
    test("list with a selected entry", async ({ page }) => {
      const errors = watchErrors(page);
      await open(page, theme);
      await expect(page.getByTestId("workspace-memory-badge")).toHaveText("3");
      await openMemory(page);
      await ready(page);
      await expect(page.getByTestId("memory-counts")).toHaveText("7 entries · 3 unverified");
      await expect(rows(page)).toHaveCount(7);
      // Pinned first, then the other kinds; the invalid entry is hidden by default.
      await expect(page.locator('[data-part="memory-group"]').first()).toHaveAttribute("data-kind", "pinned");
      await expect(row(page, "Old build script")).toHaveCount(0);
      await row(page, "Host API socket").click();
      await expect(page.getByTestId("memory-detail-title")).toHaveText("Host API socket");
      await expect(page.getByTestId("memory-detail-provenance")).toHaveText("Saved by an agent (lead) in session 01JSESSI · Updated 2026-12-05 11:30");
      await expect(page.getByRole("button", { name: "Verify" })).toBeVisible();
      await shot(page, `fug210-memory-list-${theme}`);
      expect(errors).toEqual([]);
    });

    test("edit mode", async ({ page }) => {
      await open(page, theme);
      await openMemory(page);
      await ready(page);
      await row(page, "Commit messages").click();
      await page.getByRole("button", { name: "Edit" }).click();
      await page.getByLabel("Summary").fill("Conventional Commits, issue id last, no trailers");
      await expect(page.getByRole("tab", { name: "Write" })).toBeVisible();
      await expect(page.getByRole("button", { name: "Save" })).toBeEnabled();
      await shot(page, `fug210-memory-edit-${theme}`);
    });

    test("history open", async ({ page }) => {
      await open(page, theme);
      await openMemory(page);
      await ready(page);
      await row(page, "Host API socket").click();
      await page.getByRole("button", { name: "History" }).click();
      await expect(page.locator('[data-part="memory-revision"]')).toHaveCount(3);
      await page.locator('[data-part="memory-revision"][data-revision="2"]').click();
      await expect(page.getByRole("button", { name: "Restore", exact: true })).toBeEnabled();
      await shot(page, `fug210-memory-history-${theme}`);
    });

    test("import diff", async ({ page }) => {
      await open(page, theme);
      await openMemory(page);
      await ready(page);
      await queuePick(page, "memory-laptop.md", "---\nformat: fugue-memory/1\n---\n");
      await page.getByRole("button", { name: "Import memory" }).click();
      const dialog = page.getByRole("dialog", { name: "Import memory" });
      await expect(dialog).toBeVisible();
      await expect(page.getByTestId("memory-import-summary")).toHaveText("1 add · 1 conflict · 1 label conflict · 1 identical · 1 rejected");
      await shot(page, `fug210-memory-import-${theme}`);
    });

    test("empty state", async ({ page }) => {
      await open(page, theme);
      await openMemory(page, "base-doc");
      await expect(page.getByTestId("memory-empty")).toBeVisible();
      await expect(page.getByTestId("memory-empty")).toContainText("Agents also write here");
      await shot(page, `fug210-memory-empty-${theme}`);
    });
  });
}

test.describe("flows", () => {
  test("verify marks the entry verified and lowers the count in the header and on the sidebar row", async ({ page }) => {
    await open(page, "light");
    await openMemory(page);
    await ready(page);
    await row(page, "Error codes").click();
    await page.getByRole("button", { name: "Verify" }).click();
    await expect(page.getByTestId("memory-counts")).toHaveText("7 entries · 2 unverified");
    await expect(page.getByTestId("workspace-memory-badge")).toHaveText("2");
    await expect(page.getByRole("button", { name: "Verify" })).toHaveCount(0);
    expect((await calls(page)).filter((c) => c.startsWith("verify:"))).toEqual(["verify:01JEXAMPLE0000000000000005"]);
  });

  test("invalidate asks for a reason, confirms, and hides the entry from the default list", async ({ page }) => {
    await open(page, "light");
    await openMemory(page);
    await ready(page);
    await row(page, "Vault unlock flow").click();
    await page.getByRole("button", { name: "Invalidate" }).click();
    const dialog = page.getByRole("dialog", { name: "Invalidate this entry?" });
    const confirm = dialog.getByRole("button", { name: "Invalidate entry" });
    await expect(confirm).toBeDisabled();
    await dialog.getByLabel("Reason").fill("The gate moved");
    await confirm.click();
    await expect(dialog).toHaveCount(0);
    await expect(row(page, "Vault unlock flow")).toHaveCount(0);
    await expect(page.getByTestId("memory-counts")).toHaveText("6 entries · 3 unverified");
    expect((await calls(page)).some((c) => c.startsWith("write:INVALIDATE:"))).toBe(true);
  });

  test("a stale revision shows the newer version and lets the user re-apply the edit", async ({ page }) => {
    await open(page, "light");
    await openMemory(page);
    await ready(page);
    await row(page, "Commit messages").click();
    await page.getByRole("button", { name: "Edit" }).click();
    await page.getByLabel("Summary").fill("Mine");
    await control(page, (c) => c.changeElsewhere("01JEXAMPLE0000000000000004", "An agent rewrote the body."));
    await page.getByRole("button", { name: "Save" }).click();
    const conflict = page.getByTestId("memory-conflict");
    await expect(conflict).toContainText("This entry changed while you were editing");
    await expect(page.getByTestId("memory-conflict-newer")).toContainText("An agent rewrote the body.");
    await page.getByRole("button", { name: "Re-apply my edit" }).click();
    await expect(page.getByTestId("memory-detail-title")).toHaveText("Commit messages");
    await expect(detail(page)).toContainText("Mine");
    expect(await page.getByRole("button", { name: "Verify" }).count()).toBe(0);
  });

  test("restore applies a past revision and keeps the history", async ({ page }) => {
    await open(page, "light");
    await openMemory(page);
    await ready(page);
    await row(page, "Host API socket").click();
    await page.getByRole("button", { name: "History" }).click();
    await page.locator('[data-part="memory-revision"][data-revision="1"]').click();
    await page.getByRole("button", { name: "Restore", exact: true }).click();
    await expect(page.getByTestId("memory-detail-title")).toBeVisible();
    await expect(detail(page)).toContainText("The host listens on a unix socket");
    await expect(page.getByRole("button", { name: "Verify" })).toHaveCount(0);
    expect((await calls(page)).some((c) => c.startsWith("restore:01JEXAMPLE0000000000000002@1"))).toBe(true);
    await page.getByRole("button", { name: "History" }).click();
    await expect(page.locator('[data-part="memory-revision"]')).toHaveCount(4);
  });

  test("a new entry is added verified and selected", async ({ page }) => {
    await open(page, "light");
    await openMemory(page);
    await ready(page);
    await page.getByRole("button", { name: "New entry" }).click();
    await page.getByLabel("Label").fill("Release notes");
    await page.getByLabel("Summary").fill("Where release notes live");
    await page.getByLabel("Body (markdown)").fill("In `docs/releases`.");
    await page.getByRole("button", { name: "Add entry" }).click();
    await expect(page.getByTestId("memory-detail-title")).toHaveText("Release notes");
    await expect(page.getByTestId("memory-counts")).toHaveText("8 entries · 3 unverified");
    await expect(page.getByTestId("memory-detail-provenance")).toContainText("Added by you");
  });

  test("the body editor previews the text as untrusted markdown and keeps the typed text as it is", async ({ page }) => {
    await open(page, "light");
    await openMemory(page);
    await ready(page);
    await row(page, "Commit messages").click();
    await page.getByRole("button", { name: "Edit" }).click();
    const body = page.getByLabel("Body (markdown)");
    const typed = "# Notes\n\n- a\n\n![pic](https://example.com/p.png)\n\n$x^2$";
    await body.fill(typed);
    await expect(body).toHaveValue(typed);
    await page.getByRole("tab", { name: "Preview" }).click();
    const preview = page.getByTestId("markdown-editor-preview");
    await expect(preview).toContainText("[image: pic]");
    await expect(preview.locator("img")).toHaveCount(0);
    await expect(preview.locator(".katex")).toHaveCount(1);
    await page.getByRole("tab", { name: "Write" }).click();
    await expect(page.getByLabel("Body (markdown)")).toHaveValue(typed);
  });

  test("the slot header names the workspace once", async ({ page }) => {
    await open(page, "light");
    await openMemory(page);
    const header = page.locator('[data-part="slot-header"]').filter({ hasText: "Memory · fugue" });
    await expect(header.getByText("fugue", { exact: false })).toHaveCount(1);
    await expect(header.getByText("Memory", { exact: true })).toHaveCount(0);
  });

  test("a refused write shows the host's reason without losing the form", async ({ page }) => {
    await open(page, "light");
    await openMemory(page);
    await ready(page);
    await page.getByRole("button", { name: "New entry" }).click();
    await page.getByLabel("Label").fill("Tokens");
    await page.getByLabel("Summary").fill("Where tokens live");
    await control(page, (c) => c.failNext("write", "memory.contains_secret"));
    await page.getByRole("button", { name: "Add entry" }).click();
    await expect(page.getByText("looks like it contains a secret")).toBeVisible();
    await expect(page.getByLabel("Label")).toHaveValue("Tokens");
  });

  test("search ranks hits, flags approximate ones, and filters hide what they should", async ({ page }) => {
    await open(page, "light");
    await openMemory(page);
    await ready(page);
    await page.getByLabel("Search memory").fill("socket");
    await expect(rows(page)).toHaveCount(1);
    await expect(row(page, "Host API socket")).toBeVisible();
    await page.getByLabel("Search memory").fill("sockxx");
    await expect(page.getByText("Approximate matches")).toBeVisible();
    await page.getByLabel("Search memory").fill("");
    await expect(rows(page)).toHaveCount(7);
    await page.getByRole("button", { name: "Filters" }).click();
    await page.getByRole("combobox", { name: "Validity" }).click();
    await page.getByRole("option", { name: "All" }).click();
    await expect(row(page, "Old build script")).toBeVisible();
  });

  test("export writes the host's file where the user chose, through the bridge", async ({ page }) => {
    await open(page, "light");
    await openMemory(page);
    await ready(page);
    await page.getByRole("button", { name: "Export memory" }).click();
    await expect(page.getByText("Exported memory to memory-fugue.md.")).toBeVisible();
    const files = await saved(page);
    expect(files).toHaveLength(1);
    expect(files[0]?.name).toBe("memory-fugue.md");
    expect(files[0]?.text).toContain("format: fugue-memory/1");
  });

  test("import sends the user's per-item choices, and a stale preview is offered again", async ({ page }) => {
    await open(page, "light");
    await openMemory(page);
    await ready(page);
    await queuePick(page, "memory-laptop.md", "---\nformat: fugue-memory/1\n---\n");
    await page.getByRole("button", { name: "Import memory" }).click();
    const dialog = page.getByRole("dialog", { name: "Import memory" });
    await expect(dialog).toBeVisible();
    const item = (id: string) => dialog.locator(`[data-part="import-item"][data-item-id="${id}"]`);
    await item("i2").getByRole("button", { name: "Keep both" }).click();
    await item("i3").getByRole("button", { name: "Rename imported" }).click();
    const apply = dialog.getByRole("button", { name: "Apply import" });
    await expect(apply).toBeDisabled();
    await item("i3").getByLabel("New label for Run the desktop e2e").fill("Run the e2e (laptop)");
    await expect(apply).toBeEnabled();

    // Memory moves after the preview: Apply is refused and the dialog offers a fresh preview.
    await control(page, (c) => c.touchMemory());
    await apply.click();
    await expect(dialog.getByText("Memory changed after this preview")).toBeVisible();
    await expect(apply).toBeDisabled();
    await dialog.getByRole("button", { name: "Preview again" }).click();
    await expect(dialog.getByText("Memory changed after this preview")).toHaveCount(0);
    await item("i2").getByRole("button", { name: "Keep both" }).click();
    await item("i3").getByRole("button", { name: "Rename imported" }).click();
    await item("i3").getByLabel("New label for Run the desktop e2e").fill("Run the e2e (laptop)");
    await apply.click();
    await expect(dialog).toHaveCount(0);
    await expect(page.getByText("Imported: 3 added, 0 updated, 1 skipped.")).toBeVisible();
    const applies = (await calls(page)).filter((c) => c.startsWith("apply:"));
    expect(applies[applies.length - 1]).toBe("apply:i1=TAKE_IMPORTED,i2=KEEP_BOTH,i3=RENAME(Run the e2e (laptop)),i4=SKIP");
    await expect(row(page, "Commit messages (imported)")).toBeVisible();
  });

  test("a file that is not a memory export is refused with a message", async ({ page }) => {
    await open(page, "light");
    await openMemory(page);
    await ready(page);
    await queuePick(page, "notes.md", "# just notes");
    await page.getByRole("button", { name: "Import memory" }).click();
    await expect(page.getByText("That file is not a valid Fugue memory export.")).toBeVisible();
  });

  test("entry text is untrusted: no raw html, no image request, only a public https link", async ({ page }) => {
    const requests: string[] = [];
    page.on("request", (r) => requests.push(r.url()));
    await open(page, "light");
    await openMemory(page);
    await ready(page);
    await row(page, "Host API socket").click();
    const body = page.locator('[data-part="memory-body"]');
    await expect(body).toContainText("[image: architecture diagram]");
    await expect(body.locator("img, script, b")).toHaveCount(0);
    await expect(body).toContainText("<b>raw html is shown as text</b>");
    await expect(body.getByRole("link", { name: "host-api" })).toHaveAttribute("target", "_blank");
    expect(requests.filter((u) => u.includes("example.com/diagram"))).toEqual([]);
  });

  test("a narrow slot shows one pane at a time", async ({ page }) => {
    await open(page, "light");
    await page.getByRole("button", { name: "fugue actions" }).click();
    await page.getByRole("menuitem", { name: "Memory" }).click();
    await expect(slot(page)).toBeVisible();
    await expect(page.getByRole("region", { name: "Memory entries" })).toBeVisible();
    await expect(detail(page)).toBeHidden();
    await row(page, "Commit messages").click();
    await expect(detail(page)).toBeVisible();
    await expect(page.getByRole("region", { name: "Memory entries" })).toBeHidden();
    await page.getByRole("button", { name: "All entries" }).click();
    await expect(page.getByRole("region", { name: "Memory entries" })).toBeVisible();
  });
});

import { expect, type Locator } from "@playwright/test";

/**
 * Opens a work group and every tool row in it, and waits until each really is open. A row is opened with the
 * keyboard, not a coordinate click: opening one row can push the next one down after Playwright's stability
 * check, and a click by position then lands elsewhere. A row that opens by itself (a failed one) is left alone,
 * never toggled shut.
 */
export async function expandWorkGroup(group: Locator): Promise<void> {
  const header = group.getByRole("button", { name: /Worked for/ });
  await header.press("Enter");
  await expect(header).toHaveAttribute("aria-expanded", "true");
  for (const row of await group.locator('[data-part="tool-row"]').all()) {
    const toggle = row.getByRole("button").first();
    if ((await toggle.getAttribute("aria-expanded")) === "false") await toggle.press("Enter");
    await expect(toggle).toHaveAttribute("aria-expanded", "true");
  }
}

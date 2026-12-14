const FLASH_MS = 1200;

/**
 * Scrolls the newest running step of an Events list into view and flashes it. Under reduced motion the scroll is
 * instant and nothing flashes. Focus never moves. Returns false when no step runs (it ended since the click).
 */
export function jumpToRunningStep(root: HTMLElement | null): boolean {
  const rows = root?.querySelectorAll<HTMLElement>('[data-step-running="true"]');
  const row = rows && rows.length > 0 ? rows[rows.length - 1] : undefined;
  if (!row) return false;
  const calm = globalThis.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;
  row.scrollIntoView({ block: "center", behavior: calm ? "auto" : "smooth" });
  if (!calm) {
    row.setAttribute("data-flash", "true");
    setTimeout(() => row.removeAttribute("data-flash"), FLASH_MS);
  }
  return true;
}

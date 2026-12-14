import { useCallback, useEffect, useRef } from "react";

const FLASH_MS = 1200;

type Flashes = Map<HTMLElement, ReturnType<typeof setTimeout>>;

/** The row to show: a step that waits for the user outranks one that runs; among equals, the newest. */
function target(root: HTMLElement | null): HTMLElement | undefined {
  const rows = root ? [...root.querySelectorAll<HTMLElement>('[data-step-running="true"]')] : [];
  return rows.findLast((r) => r.getAttribute("data-state") === "waiting") ?? rows.at(-1);
}

/**
 * Scrolls the step in progress of an Events list into view and flashes it. Under reduced motion the scroll is
 * instant and nothing flashes. Focus never moves. Returns false when no step is in progress (it ended since the
 * click). `flashes` holds the pending flash timers, one per row, so a second click restarts the flash.
 */
export function jumpToRunningStep(root: HTMLElement | null, flashes: Flashes = new Map()): boolean {
  const row = target(root);
  if (!row) return false;
  const calm = globalThis.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;
  row.scrollIntoView({ block: "center", behavior: calm ? "auto" : "smooth" });
  if (!calm) {
    const pending = flashes.get(row);
    if (pending !== undefined) clearTimeout(pending);
    row.setAttribute("data-flash", "true");
    flashes.set(
      row,
      setTimeout(() => {
        row.removeAttribute("data-flash");
        flashes.delete(row);
      }, FLASH_MS),
    );
  }
  return true;
}

/** The Events list ref and the jump to hand the Now bar; a flash still pending when the list goes away is cancelled. */
export function useRunningStepJump(): { readonly eventsRef: React.RefObject<HTMLDivElement | null>; readonly jump: () => void } {
  const eventsRef = useRef<HTMLDivElement>(null);
  const flashes = useRef<Flashes>(new Map());
  useEffect(() => {
    const pending = flashes.current;
    return () => {
      for (const [row, timer] of pending) {
        clearTimeout(timer);
        row.removeAttribute("data-flash");
      }
      pending.clear();
    };
  }, []);
  const jump = useCallback(() => void jumpToRunningStep(eventsRef.current, flashes.current), []);
  return { eventsRef, jump };
}

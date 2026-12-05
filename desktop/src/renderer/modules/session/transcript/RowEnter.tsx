import { createContext, type ReactNode, useContext, useLayoutEffect, useRef } from "react";
import type { RowEnterController } from "./rowEnterModel";

/** The transcript's enter controller; absent outside a transcript, where nothing enters. */
export const RowEnterContext = createContext<RowEnterController | null>(null);

/** A row this far below the visible area still enters: the list has not scrolled to it yet when it arrives. */
const NEAR_VIEWPORT_PX = 480;

function reducedMotion(): boolean {
  return typeof window !== "undefined" && Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
}

function isVisible(el: HTMLElement): boolean {
  if (el.offsetParent === null) return false;
  const box = el.getBoundingClientRect();
  if (box.height === 0) return false;
  const viewport = el.closest("[data-part='virtual-list-viewport']")?.getBoundingClientRect();
  return !viewport || (box.top < viewport.bottom + NEAR_VIEWPORT_PX && box.bottom > viewport.top);
}

/**
 * Wraps one row's content (never the virtual list's positioned slot, so the measured height is right from the
 * first frame). When the item arrived live and the row is shown, it fades in and rises on the Smooth token,
 * after the delay the queue gives it (`.row-enter` in tokens.css).
 */
export function RowEnter({ itemId, children }: { readonly itemId: string; readonly children: ReactNode }) {
  const controller = useContext(RowEnterContext);
  const ref = useRef<HTMLDivElement>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a row enters once, when it mounts
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || !controller) return;
    const delay = controller.claim(itemId, performance.now(), { visible: isVisible(el), reducedMotion: reducedMotion() });
    if (delay === undefined) return;
    el.style.setProperty("--row-enter-delay", `${delay}ms`);
    el.setAttribute("data-enter", String(delay));
    const done = () => el.removeAttribute("data-enter");
    el.addEventListener("animationend", done, { once: true });
    el.addEventListener("animationcancel", done, { once: true });
  }, []);
  return (
    <div ref={ref} data-part="row-enter">
      {children}
    </div>
  );
}

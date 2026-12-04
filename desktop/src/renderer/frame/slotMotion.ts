import { type RefObject, useCallback, useLayoutEffect, useRef } from "react";
import { SMOOTH_TRANSITION_FALLBACK_MS } from "../../kit";
import type { SlotGridState } from "./types";

const POSITION_EPSILON_PX = 0.5;
const SCALE_EPSILON = 0.005;

export function prefersReducedMotion(): boolean {
  return typeof window !== "undefined" && Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
}

export function slotGridLayoutKey(state: SlotGridState): string {
  const colsKey = state.columns.map((c) => `${c.widthWeight}:${c.slots.map((s) => `${s.id}:${s.kind}`).join(",")}`).join(";");
  return `${state.maximizedSlotId ?? ""}|${colsKey}`;
}

export function snapshotSlotRects(gridEl: HTMLElement | null): Map<string, DOMRect> {
  const rects = new Map<string, DOMRect>();
  if (!gridEl) return rects;

  const containers = gridEl.querySelectorAll<HTMLElement>('[data-part="slot-container"][data-testid]');
  for (const el of containers) {
    const testId = el.getAttribute("data-testid");
    if (!testId?.startsWith("slot-")) continue;
    const slotId = testId.slice("slot-".length);
    const rect = el.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) {
      rects.set(slotId, rect);
    }
  }
  return rects;
}

interface ActiveCleanup {
  cancel: () => void;
}

function registerTransitionCleanup(el: HTMLElement, expectedProps: readonly string[], cleanups: Map<HTMLElement, ActiveCleanup>): void {
  cleanups.get(el)?.cancel();

  let timer: ReturnType<typeof setTimeout> | null = null;
  const finish = () => {
    el.removeEventListener("transitionend", onEnd);
    if (timer !== null) clearTimeout(timer);
    cleanups.delete(el);
    el.style.transition = "";
    el.style.transformOrigin = "";
    el.style.opacity = "";
    el.style.willChange = "";
  };

  const onEnd = (event: TransitionEvent) => {
    if (event.target !== el || !expectedProps.includes(event.propertyName)) return;
    finish();
  };

  el.addEventListener("transitionend", onEnd);
  timer = setTimeout(finish, SMOOTH_TRANSITION_FALLBACK_MS);

  cleanups.set(el, {
    cancel: () => {
      el.removeEventListener("transitionend", onEnd);
      if (timer !== null) clearTimeout(timer);
      cleanups.delete(el);
    },
  });
}

/**
 * FLIP layout animator for SlotGrid:
 * - Captures pre-dispatch slot bounding boxes via `snapshot()`
 * - After React commits a layout change, measures final boxes once, inverts via GPU transforms,
 *   forces a single reflow, and plays Smooth/Snappy CSS transitions.
 * - Under `prefers-reduced-motion: reduce`, skips all transforms/opacity transitions.
 */
export function useSlotGridFlip(gridRef: RefObject<HTMLDivElement | null>, state: SlotGridState): () => void {
  const pendingFirstRectsRef = useRef<Map<string, DOMRect> | null>(null);
  const prevLayoutKeyRef = useRef<string>(slotGridLayoutKey(state));
  const cleanupsRef = useRef<Map<HTMLElement, ActiveCleanup>>(new Map());

  const captureBeforeDispatch = useCallback(() => {
    if (prefersReducedMotion()) {
      pendingFirstRectsRef.current = null;
      return;
    }
    pendingFirstRectsRef.current = snapshotSlotRects(gridRef.current);
  }, [gridRef]);

  useLayoutEffect(() => {
    const nextKey = slotGridLayoutKey(state);
    if (nextKey === prevLayoutKeyRef.current) {
      pendingFirstRectsRef.current = null;
      return;
    }
    prevLayoutKeyRef.current = nextKey;

    const firstRects = pendingFirstRectsRef.current;
    pendingFirstRectsRef.current = null;

    const gridEl = gridRef.current;
    if (!gridEl || !firstRects || prefersReducedMotion()) return;

    const containers = Array.from(gridEl.querySelectorAll<HTMLElement>('[data-part="slot-container"][data-testid]'));
    const visible: { id: string; el: HTMLElement }[] = [];
    for (const el of containers) {
      const testId = el.getAttribute("data-testid");
      if (!testId?.startsWith("slot-")) continue;
      if (el.closest("[hidden]")) continue;
      visible.push({ id: testId.slice("slot-".length), el });
    }

    // 1. Reset any active transforms so final layout measurements are un-transformed.
    for (const { el } of visible) {
      cleanupsRef.current.get(el)?.cancel();
      el.style.transition = "none";
      el.style.transform = "";
      el.style.opacity = "";
      el.style.transformOrigin = "";
    }

    // 2. Measure final boxes once.
    const lastRects = new Map<string, DOMRect>();
    for (const { id, el } of visible) {
      const rect = el.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0) {
        lastRects.set(id, rect);
      }
    }

    // 3. Invert in a batch.
    const pending: { el: HTMLElement; kind: "flip" | "enter" }[] = [];
    const untouched: HTMLElement[] = [];

    for (const { id, el } of visible) {
      const last = lastRects.get(id);
      if (!last) {
        untouched.push(el);
        continue;
      }
      const first = firstRects.get(id);
      if (first) {
        const dx = first.left - last.left;
        const dy = first.top - last.top;
        const sx = first.width / last.width;
        const sy = first.height / last.height;
        if (Math.abs(dx) > POSITION_EPSILON_PX || Math.abs(dy) > POSITION_EPSILON_PX || Math.abs(sx - 1) > SCALE_EPSILON || Math.abs(sy - 1) > SCALE_EPSILON) {
          el.style.transformOrigin = "top left";
          el.style.transform = `translate3d(${dx}px, ${dy}px, 0) scale(${sx}, ${sy})`;
          el.style.willChange = "transform";
          pending.push({ el, kind: "flip" });
        } else {
          untouched.push(el);
        }
      } else {
        el.style.transformOrigin = "center center";
        el.style.opacity = "0";
        el.style.transform = "scale(0.97)";
        el.style.willChange = "transform, opacity";
        pending.push({ el, kind: "enter" });
      }
    }

    for (const el of untouched) {
      el.style.transition = "";
    }

    if (pending.length === 0) return;

    // 4. Commit inverted start frame with a single reflow.
    void gridEl.offsetWidth;

    // 5. Play Smooth/Snappy transitions via GPU-composited properties.
    for (const { el, kind } of pending) {
      if (kind === "flip") {
        el.style.transition = "transform var(--duration-smooth) var(--ease-smooth)";
        el.style.transform = "";
        registerTransitionCleanup(el, ["transform"], cleanupsRef.current);
      } else {
        el.style.transition = "opacity var(--duration-snappy) var(--ease-snappy), transform var(--duration-snappy) var(--ease-snappy)";
        el.style.opacity = "1";
        el.style.transform = "";
        registerTransitionCleanup(el, ["opacity", "transform"], cleanupsRef.current);
      }
    }
  });

  useLayoutEffect(() => {
    const cleanups = cleanupsRef.current;
    return () => {
      for (const item of cleanups.values()) {
        item.cancel();
      }
      cleanups.clear();
    };
  }, []);

  return captureBeforeDispatch;
}

import { type PointerEvent as ReactPointerEvent, type RefObject, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { SMOOTH_TRANSITION_FALLBACK_MS } from "../../kit";
import { computeSlotDropTarget, type SlotDropTarget, type SlotRect } from "./slotDropModel";
import { canDragSlot, listSlots, type SlotGridAction } from "./slotGridModel";
import { prefersReducedMotion, runSlotGridTransition } from "./slotMotion";
import type { SlotGridState } from "./types";

const DRAG_THRESHOLD_PX = 5;

interface DragSession {
  readonly slotId: string;
  readonly slotEl: HTMLElement;
  readonly startX: number;
  readonly startY: number;
  active: boolean;
  slotRects: readonly SlotRect[];
  gridRect: DOMRect | null;
}

function sameDropTarget(a: SlotDropTarget | null, b: SlotDropTarget | null): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  return a.kind === b.kind && a.targetSlotId === b.targetSlotId && a.targetColIndex === b.targetColIndex && a.targetRowIndex === b.targetRowIndex;
}

function measureVisibleSlotRects(gridEl: HTMLElement, state: SlotGridState): SlotRect[] {
  const out: SlotRect[] = [];
  for (const pos of listSlots(state)) {
    const el = gridEl.querySelector<HTMLElement>(`[data-part="slot-container"][data-testid="slot-${pos.pane.id}"]`);
    if (!el || el.closest("[hidden]")) continue;
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) continue;
    out.push({
      slotId: pos.pane.id,
      colIndex: pos.colIndex,
      rowIndex: pos.rowIndex,
      left: rect.left,
      top: rect.top,
      width: rect.width,
      height: rect.height,
    });
  }
  return out;
}

function computeIndicatorBox(
  target: SlotDropTarget,
  slotRects: readonly SlotRect[],
  gridRect: DOMRect,
): { left: number; top: number; width: number; height: number } | null {
  const targetRect = slotRects.find((r) => r.slotId === target.targetSlotId);
  if (!targetRect) return null;

  if (target.kind === "swap") {
    return {
      left: targetRect.left - gridRect.left,
      top: targetRect.top - gridRect.top,
      width: targetRect.width,
      height: targetRect.height,
    };
  }

  if (target.kind === "column-before" || target.kind === "column-after") {
    let colTop = targetRect.top;
    let colBottom = targetRect.top + targetRect.height;
    for (const r of slotRects) {
      if (r.colIndex !== target.targetColIndex) continue;
      if (r.top < colTop) colTop = r.top;
      if (r.top + r.height > colBottom) colBottom = r.top + r.height;
    }
    const bandWidth = Math.max(24, Math.round(targetRect.width * 0.25));
    const left = target.kind === "column-before" ? targetRect.left - gridRect.left : targetRect.left + targetRect.width - bandWidth - gridRect.left;
    return {
      left,
      top: colTop - gridRect.top,
      width: bandWidth,
      height: colBottom - colTop,
    };
  }

  const bandHeight = Math.max(24, Math.round(targetRect.height * 0.45));
  const top = target.kind === "row-before" ? targetRect.top - gridRect.top : targetRect.top + targetRect.height - bandHeight - gridRect.top;
  return {
    left: targetRect.left - gridRect.left,
    top,
    width: targetRect.width,
    height: bandHeight,
  };
}

function clearDragAppearance(el: HTMLElement): void {
  el.classList.remove("slot-dragging");
  el.removeAttribute("data-slot-dragging");
  el.style.transition = "";
  el.style.transform = "";
  el.style.willChange = "";
}

function animateDragCancelReturn(el: HTMLElement): void {
  if (prefersReducedMotion()) {
    clearDragAppearance(el);
    return;
  }

  let timer: ReturnType<typeof setTimeout> | null = null;
  const finish = () => {
    el.removeEventListener("transitionend", onEnd);
    if (timer !== null) clearTimeout(timer);
    clearDragAppearance(el);
  };
  const onEnd = (event: TransitionEvent) => {
    if (event.target !== el || event.propertyName !== "transform") return;
    finish();
  };

  el.addEventListener("transitionend", onEnd);
  timer = setTimeout(finish, SMOOTH_TRANSITION_FALLBACK_MS);
  el.style.transition = "transform var(--duration-smooth) var(--ease-smooth)";
  el.style.transform = "";
}

export interface UseSlotDragResult {
  readonly draggingSlotId: string | null;
  readonly dropTarget: SlotDropTarget | null;
  readonly indicatorRef: RefObject<HTMLDivElement | null>;
  readonly startSlotDrag: (slotId: string, event: ReactPointerEvent<HTMLElement>) => void;
}

export function useSlotDrag(gridRef: RefObject<HTMLDivElement | null>, state: SlotGridState, dispatch: (action: SlotGridAction) => void): UseSlotDragResult {
  const [draggingSlotId, setDraggingSlotId] = useState<string | null>(null);
  const [dropTarget, setDropTarget] = useState<SlotDropTarget | null>(null);
  const indicatorRef = useRef<HTMLDivElement | null>(null);

  const stateRef = useRef(state);
  stateRef.current = state;
  const dispatchRef = useRef(dispatch);
  dispatchRef.current = dispatch;

  const sessionRef = useRef<DragSession | null>(null);
  const dropTargetRef = useRef<SlotDropTarget | null>(null);
  const activeSlotRectsRef = useRef<readonly SlotRect[]>([]);
  const activeGridRectRef = useRef<DOMRect | null>(null);
  const hadIndicatorRef = useRef(false);

  const detachListenersRef = useRef<(() => void) | null>(null);

  const finishDrag = useCallback((commitDrop: boolean) => {
    detachListenersRef.current?.();
    detachListenersRef.current = null;

    const session = sessionRef.current;
    sessionRef.current = null;

    const target = dropTargetRef.current;
    dropTargetRef.current = null;
    activeSlotRectsRef.current = [];
    activeGridRectRef.current = null;
    setDraggingSlotId(null);
    setDropTarget(null);

    if (!session?.active) return;

    if (commitDrop && target) {
      // AppFrame passes drop_slot through without a transition; this one owns the drop. Everything
      // runs inside the update callback: the old capture still shows the dragged card at its
      // release position (drag styles intact), and the styles clear before the new capture, so the
      // card and the resized siblings animate to the dropped layout together.
      const sourceSlotId = session.slotId;
      runSlotGridTransition(() => {
        dispatchRef.current({ type: "drop_slot", sourceSlotId, target });
        clearDragAppearance(session.slotEl);
      });
      return;
    }

    animateDragCancelReturn(session.slotEl);
  }, []);

  useEffect(() => {
    return () => {
      detachListenersRef.current?.();
      detachListenersRef.current = null;
      if (sessionRef.current?.active) {
        clearDragAppearance(sessionRef.current.slotEl);
      }
      sessionRef.current = null;
    };
  }, []);

  useLayoutEffect(() => {
    const ind = indicatorRef.current;
    if (!ind || !dropTarget || !activeGridRectRef.current) {
      hadIndicatorRef.current = false;
      return;
    }
    const box = computeIndicatorBox(dropTarget, activeSlotRectsRef.current, activeGridRectRef.current);
    if (!box) return;

    if (!hadIndicatorRef.current) {
      ind.style.transition = "none";
      ind.style.transform = `translate3d(${box.left}px, ${box.top}px, 0)`;
      ind.style.width = `${box.width}px`;
      ind.style.height = `${box.height}px`;
      void ind.offsetWidth;
      ind.style.transition = "";
      hadIndicatorRef.current = true;
      return;
    }

    ind.style.transform = `translate3d(${box.left}px, ${box.top}px, 0)`;
    ind.style.width = `${box.width}px`;
    ind.style.height = `${box.height}px`;
  }, [dropTarget]);

  const startSlotDrag = useCallback(
    (slotId: string, event: ReactPointerEvent<HTMLElement>) => {
      if (event.button !== 0) return;
      const eventTarget = event.target as HTMLElement | null;
      if (eventTarget?.closest('button, a, input, textarea, select, [role="button"], [role="menuitem"], [data-no-drag="true"]')) {
        return;
      }
      if (!canDragSlot(stateRef.current, slotId)) return;

      const slotEl = event.currentTarget.closest<HTMLElement>('[data-part="slot-container"]');
      if (!slotEl) return;

      detachListenersRef.current?.();

      const session: DragSession = {
        slotId,
        slotEl,
        startX: event.clientX,
        startY: event.clientY,
        active: false,
        slotRects: [],
        gridRect: null,
      };
      sessionRef.current = session;

      const onPointerMove = (moveEvent: PointerEvent) => {
        const current = sessionRef.current;
        if (!current) return;
        const dx = moveEvent.clientX - current.startX;
        const dy = moveEvent.clientY - current.startY;

        if (!current.active) {
          if (Math.hypot(dx, dy) < DRAG_THRESHOLD_PX) return;
          const gridEl = gridRef.current;
          if (!gridEl) return;
          current.active = true;
          current.slotRects = measureVisibleSlotRects(gridEl, stateRef.current);
          current.gridRect = gridEl.getBoundingClientRect();
          activeSlotRectsRef.current = current.slotRects;
          activeGridRectRef.current = current.gridRect;

          current.slotEl.classList.add("slot-dragging");
          current.slotEl.setAttribute("data-slot-dragging", "true");
          current.slotEl.style.willChange = "transform";
          setDraggingSlotId(current.slotId);
        }

        current.slotEl.style.transition = "none";
        current.slotEl.style.transform = `translate3d(${dx}px, ${dy}px, 0)`;

        const nextTarget = computeSlotDropTarget(stateRef.current, current.slotId, { x: moveEvent.clientX, y: moveEvent.clientY }, current.slotRects);
        if (!sameDropTarget(dropTargetRef.current, nextTarget)) {
          dropTargetRef.current = nextTarget;
          setDropTarget(nextTarget);
        }
      };

      const onPointerUp = () => finishDrag(true);
      const onPointerCancel = () => finishDrag(false);
      const onKeyDown = (keyEvent: KeyboardEvent) => {
        if (keyEvent.key !== "Escape") return;
        if (!sessionRef.current?.active) return;
        keyEvent.preventDefault();
        keyEvent.stopPropagation();
        finishDrag(false);
      };

      window.addEventListener("pointermove", onPointerMove);
      window.addEventListener("pointerup", onPointerUp);
      window.addEventListener("pointercancel", onPointerCancel);
      window.addEventListener("keydown", onKeyDown, true);

      detachListenersRef.current = () => {
        window.removeEventListener("pointermove", onPointerMove);
        window.removeEventListener("pointerup", onPointerUp);
        window.removeEventListener("pointercancel", onPointerCancel);
        window.removeEventListener("keydown", onKeyDown, true);
      };
    },
    [finishDrag, gridRef],
  );

  return { draggingSlotId, dropTarget, indicatorRef, startSlotDrag };
}

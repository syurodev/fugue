import { type KeyboardEvent, type PointerEvent as ReactPointerEvent, type Ref, useCallback, useEffect, useRef } from "react";
import { cn } from "./cn";
import { clampSize, type ResizeAxis, resizeKeyTarget } from "./resizeModel";

export interface ResizeHandleProps {
  /** "horizontal" is a vertical bar between side-by-side panes (it moves left and right); "vertical" is a horizontal bar between stacked panes. */
  readonly axis: ResizeAxis;
  readonly label: string;
  /** The leading pane's size in px, and the range it may take. */
  readonly value: number;
  readonly min: number;
  readonly max: number;
  /** Called with the leading pane's new size while the pointer moves, and once per key press. */
  readonly onResize: (next: number) => void;
  /**
   * A drag or a key press starts and ends. `size` is the size the pointer or key reached. `committed` is false when the drag was
   * cancelled (Escape, pointer cancel, a lost button or window, an unmount) or ended where it began: the owner puts the start size back.
   */
  readonly onResizeStart?: () => void;
  readonly onResizeEnd?: (committed: boolean, size: number) => void;
  /** Double-click: back to the default size. */
  readonly onReset?: () => void;
  readonly className?: string;
  readonly testId?: string;
  readonly ref?: Ref<HTMLDivElement>;
}

interface DragStart {
  readonly pointerId: number;
  readonly origin: number;
  readonly value: number;
  readonly min: number;
  readonly max: number;
  /** The size the last move reported. */
  last: number;
}

/**
 * A drag handle for the gutter between two panes: a 4px bar with a wider hit area, a line on hover, focus and drag, pointer capture
 * for the drag, and the WAI-ARIA window splitter keys. It only reports sizes; the owner decides what they mean and never animates
 * them while a drag is running.
 */
export function ResizeHandle({ axis, label, value, min, max, onResize, onResizeStart, onResizeEnd, onReset, className, testId, ref }: ResizeHandleProps) {
  const drag = useRef<DragStart | null>(null);
  const horizontal = axis === "horizontal";
  const element = useRef<HTMLDivElement | null>(null);
  // The callbacks a drag finishes through are the latest ones, also when it ends from a window event or an unmount.
  const latest = useRef({ onResize, onResizeEnd });
  latest.current = { onResize, onResizeEnd };

  const finish = (committed: boolean) => {
    const start = drag.current;
    const el = element.current;
    if (!start) return;
    drag.current = null;
    window.removeEventListener("blur", onBlur);
    el?.removeAttribute("data-resizing");
    if (el?.hasPointerCapture?.(start.pointerId)) el.releasePointerCapture(start.pointerId);
    // A press that never moved is not a change: nothing to commit.
    const changed = committed && start.last !== start.value;
    if (!changed) latest.current.onResize(start.value);
    latest.current.onResizeEnd?.(changed, changed ? start.last : start.value);
  };
  // One listener for the life of the handle, so the same reference is added and removed whichever render ends the drag.
  const finishRef = useRef(finish);
  finishRef.current = finish;
  const onBlur = useRef(() => finishRef.current(false)).current;

  // Unmounting mid-drag (the sidebar collapses, a slot is maximized) must not leave the owner holding a half-painted size.
  useEffect(() => () => finishRef.current(false), []);

  const setElement = useCallback(
    (node: HTMLDivElement | null) => {
      element.current = node;
      if (typeof ref === "function") ref(node);
      else if (ref) ref.current = node;
    },
    [ref],
  );

  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.button !== 0 || event.isPrimary === false || drag.current) return;
    // The handle is not part of a slot: the press must neither activate one nor start a header drag.
    event.stopPropagation();
    event.preventDefault();
    const el = event.currentTarget;
    el.focus({ preventScroll: true });
    el.setPointerCapture?.(event.pointerId);
    el.setAttribute("data-resizing", "true");
    drag.current = { pointerId: event.pointerId, origin: horizontal ? event.clientX : event.clientY, value, min, max, last: value };
    window.addEventListener("blur", onBlur);
    onResizeStart?.();
  };

  const onPointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    const start = drag.current;
    if (!start || event.pointerId !== start.pointerId) return;
    // The button was released where this page did not see it (another window took the pointer): the drag is over.
    if (event.buttons === 0) {
      finish(false);
      return;
    }
    const delta = (horizontal ? event.clientX : event.clientY) - start.origin;
    start.last = clampSize(start.value + delta, start.min, start.max);
    onResize(start.last);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.nativeEvent.isComposing) return;
    if (event.key === "Escape" && drag.current) {
      event.preventDefault();
      finish(false);
      return;
    }
    if (drag.current || event.altKey || event.ctrlKey || event.metaKey) return;
    const next = resizeKeyTarget(event.key, event.shiftKey, { value, min, max });
    if (next === null) return;
    event.preventDefault();
    if (next === value) return;
    onResizeStart?.();
    onResize(next);
    onResizeEnd?.(true, next);
  };

  return (
    // biome-ignore lint/a11y/useSemanticElements: a window splitter is a focusable separator; <hr> cannot take focus or value attributes.
    <div
      ref={setElement}
      role="separator"
      tabIndex={0}
      aria-label={label}
      aria-orientation={horizontal ? "vertical" : "horizontal"}
      aria-valuenow={Math.round(value)}
      aria-valuemin={Math.round(min)}
      aria-valuemax={Math.round(max)}
      data-part="resize-handle"
      data-testid={testId}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={() => finish(true)}
      onPointerCancel={() => finish(false)}
      // A pointerup ends the drag first (and clears it), so a capture lost while a drag is still running was never released by the user.
      onLostPointerCapture={() => finish(false)}
      onDoubleClick={onReset}
      onKeyDown={onKeyDown}
      className={cn(
        "group/resize relative z-sticky shrink-0 touch-none select-none outline-none",
        // A 12px hit target around the 4px gutter.
        "before:absolute before:content-['']",
        horizontal ? "w-1 cursor-col-resize before:inset-y-0 before:-inset-x-1" : "h-1 cursor-row-resize before:-inset-y-1 before:inset-x-0",
        className,
      )}
    >
      <span
        aria-hidden
        className={cn(
          "pointer-events-none absolute rounded-full bg-focus-border opacity-0 transition-opacity duration-[var(--duration-snappy)]",
          "group-hover/resize:opacity-100 group-focus-visible/resize:opacity-100 group-data-[resizing=true]/resize:opacity-100",
          horizontal ? "inset-y-0 left-1/2 w-0.5 -translate-x-1/2" : "inset-x-0 top-1/2 h-0.5 -translate-y-1/2",
        )}
      />
    </div>
  );
}

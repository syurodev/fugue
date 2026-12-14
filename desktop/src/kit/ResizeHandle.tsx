import { type KeyboardEvent, type PointerEvent as ReactPointerEvent, type Ref, useRef } from "react";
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
  /** A drag or a key press starts and ends; `committed` is false when Escape put the start size back. */
  readonly onResizeStart?: () => void;
  readonly onResizeEnd?: (committed: boolean) => void;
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
}

/**
 * A drag handle for the gutter between two panes: a 4px bar with a wider hit area, a line on hover, focus and drag, pointer capture
 * for the drag, and the WAI-ARIA window splitter keys. It only reports sizes; the owner decides what they mean and never animates
 * them while a drag is running.
 */
export function ResizeHandle({ axis, label, value, min, max, onResize, onResizeStart, onResizeEnd, onReset, className, testId, ref }: ResizeHandleProps) {
  const drag = useRef<DragStart | null>(null);
  const horizontal = axis === "horizontal";

  const finish = (el: HTMLElement, committed: boolean) => {
    const start = drag.current;
    if (!start) return;
    drag.current = null;
    el.removeAttribute("data-resizing");
    if (el.hasPointerCapture?.(start.pointerId)) el.releasePointerCapture(start.pointerId);
    onResizeEnd?.(committed);
  };

  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.button !== 0 || !event.isPrimary || drag.current) return;
    // The handle is not part of a slot: the press must neither activate one nor start a header drag.
    event.stopPropagation();
    event.preventDefault();
    const el = event.currentTarget;
    el.focus({ preventScroll: true });
    el.setPointerCapture(event.pointerId);
    el.setAttribute("data-resizing", "true");
    drag.current = { pointerId: event.pointerId, origin: horizontal ? event.clientX : event.clientY, value, min, max };
    onResizeStart?.();
  };

  const onPointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    const start = drag.current;
    if (!start || event.pointerId !== start.pointerId) return;
    const delta = (horizontal ? event.clientX : event.clientY) - start.origin;
    onResize(clampSize(start.value + delta, start.min, start.max));
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.nativeEvent.isComposing) return;
    if (event.key === "Escape" && drag.current) {
      event.preventDefault();
      onResize(drag.current.value);
      finish(event.currentTarget, false);
      return;
    }
    if (drag.current || event.altKey || event.ctrlKey || event.metaKey) return;
    const next = resizeKeyTarget(event.key, event.shiftKey, { value, min, max });
    if (next === null) return;
    event.preventDefault();
    if (next === value) return;
    onResizeStart?.();
    onResize(next);
    onResizeEnd?.(true);
  };

  return (
    // biome-ignore lint/a11y/useSemanticElements: a window splitter is a focusable separator; <hr> cannot take focus or value attributes.
    <div
      ref={ref}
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
      onPointerUp={(event) => finish(event.currentTarget, true)}
      onPointerCancel={(event) => finish(event.currentTarget, true)}
      onLostPointerCapture={(event) => finish(event.currentTarget, true)}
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

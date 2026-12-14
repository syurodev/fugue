import { useEffect, useRef, useState } from "react";
import { ResizeHandle } from "../../kit";
import type { SlotGridAction } from "./slotGridModel";
import { MIN_COLUMN_PX, MIN_ROW_PX, type NeighbourSizes, neighbourRange, resizeNeighbours } from "./slotResizeModel";

export interface SlotResizeHandleProps {
  /** "column" sits between two columns, "row" between the two rows of one column. */
  readonly kind: "column" | "row";
  /** The column that follows a column gutter, or the column of a row gutter. */
  readonly index: number;
  /** The weights of the two neighbours now. */
  readonly weights: readonly [number, number];
  readonly dispatch: (action: SlotGridAction) => void;
}

const WEIGHT_VAR = { column: "--col-weight", row: "--row-weight" } as const;

interface Pair {
  readonly a: HTMLElement;
  readonly b: HTMLElement;
}

/** The two panes the handle sits between: its previous and next sibling (a gutter is never first or last). */
function pairOf(handle: HTMLElement | null): Pair | null {
  const a = handle?.previousElementSibling;
  const b = handle?.nextElementSibling;
  return a instanceof HTMLElement && b instanceof HTMLElement ? { a, b } : null;
}

function sizeOf(el: HTMLElement, kind: "column" | "row"): number {
  const rect = el.getBoundingClientRect();
  return kind === "column" ? rect.width : rect.height;
}

/**
 * The drag handle in the 4px gutter between two columns or two rows of the slot grid. While a drag runs it writes the two
 * neighbours' weights straight to their CSS variables, so the sizes follow the pointer 1:1 with no React render and no view
 * transition; the weights go to the grid state once, when the drag ends. Escape puts the start weights back.
 */
export function SlotResizeHandle({ kind, index, weights, dispatch }: SlotResizeHandleProps) {
  const ref = useRef<HTMLDivElement | null>(null);
  const start = useRef<{ sizes: NeighbourSizes; pair: Pair } | null>(null);
  const live = useRef<readonly [number, number]>(weights);
  const minPx = kind === "column" ? MIN_COLUMN_PX : MIN_ROW_PX;
  // The sizes of the neighbours, kept current by observers, for the separator's aria values.
  const [sizes, setSizes] = useState({ a: 0, b: 0 });

  useEffect(() => {
    const pair = pairOf(ref.current);
    if (!pair) return;
    const read = () => setSizes({ a: Math.round(sizeOf(pair.a, kind)), b: Math.round(sizeOf(pair.b, kind)) });
    read();
    const observer = new ResizeObserver(read);
    observer.observe(pair.a);
    observer.observe(pair.b);
    return () => observer.disconnect();
  }, [kind]);

  const range = neighbourRange({ sizeA: sizes.a, sizeB: sizes.b, minPx });

  const paint = (pair: Pair, next: readonly [number, number]) => {
    live.current = next;
    pair.a.style.setProperty(WEIGHT_VAR[kind], String(next[0]));
    pair.b.style.setProperty(WEIGHT_VAR[kind], String(next[1]));
  };

  const commit = (next: readonly [number, number]) =>
    dispatch(kind === "column" ? { type: "resize_columns", index: index - 1, weights: next } : { type: "resize_rows", colIndex: index, row: 0, weights: next });

  return (
    <ResizeHandle
      ref={ref}
      axis={kind === "column" ? "horizontal" : "vertical"}
      label={kind === "column" ? "Resize columns" : "Resize rows"}
      testId={`slot-resize-${kind}-${index}`}
      value={sizes.a}
      min={range.min}
      max={range.max}
      onResizeStart={() => {
        const pair = pairOf(ref.current);
        if (!pair) return;
        // Measure when the drag starts: the weights per pixel are only valid for the sizes the grid has right now.
        start.current = { pair, sizes: { sizeA: sizeOf(pair.a, kind), sizeB: sizeOf(pair.b, kind), weightA: weights[0], weightB: weights[1], minPx } };
        live.current = weights;
        pair.a.closest<HTMLElement>('[data-part="slot-grid"]')?.setAttribute("data-resizing", kind);
      }}
      onResize={(next) => {
        const s = start.current;
        if (s) paint(s.pair, resizeNeighbours(s.sizes, next));
      }}
      onResizeEnd={(committed) => {
        const s = start.current;
        start.current = null;
        if (!s) return;
        s.pair.a.closest<HTMLElement>('[data-part="slot-grid"]')?.removeAttribute("data-resizing");
        if (committed) commit(live.current);
        else paint(s.pair, [s.sizes.weightA, s.sizes.weightB]);
      }}
      onReset={() => commit([1, 1])}
    />
  );
}

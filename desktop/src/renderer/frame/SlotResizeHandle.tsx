import { useEffect, useRef, useState } from "react";
import { ResizeHandle } from "../../kit";
import type { SlotGridAction } from "./slotGridModel";
import { MIN_COLUMN_PX, MIN_ROW_PX, type NeighbourSizes, neighbourRange, resizeNeighbours } from "./slotResizeModel";

export interface SlotResizeHandleProps {
  /** "column" sits between two columns, "row" between the two rows of one column. */
  readonly kind: "column" | "row";
  /** For a column gutter, the index of the column after it (so the pair is `index - 1` and `index`); for a row gutter, the index of its column. */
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

/** The two panes the handle sits between: its previous and next sibling, looked up when needed because a pane can remount under it. */
function pairOf(handle: HTMLElement | null): Pair | null {
  const a = handle?.previousElementSibling;
  const b = handle?.nextElementSibling;
  return a instanceof HTMLElement && b instanceof HTMLElement ? { a, b } : null;
}

function paintWeights(pair: Pair, kind: "column" | "row", next: readonly [number, number]): void {
  pair.a.style.setProperty(WEIGHT_VAR[kind], String(next[0]));
  pair.b.style.setProperty(WEIGHT_VAR[kind], String(next[1]));
}

function sizeOf(el: HTMLElement, kind: "column" | "row"): number {
  const rect = el.getBoundingClientRect();
  return kind === "column" ? rect.width : rect.height;
}

const gridOf = (pair: Pair): HTMLElement | null => pair.a.closest<HTMLElement>('[data-part="slot-grid"]');

/**
 * The drag handle in the 4px gutter between two columns or two rows of the slot grid. While a drag runs it writes the two
 * neighbours' weights straight to their CSS variables, so the sizes follow the pointer 1:1 with no React render and no view
 * transition; the weights go to the grid state once, when the drag ends. A cancelled drag puts the start weights back.
 */
export function SlotResizeHandle({ kind, index, weights, dispatch }: SlotResizeHandleProps) {
  const ref = useRef<HTMLDivElement | null>(null);
  const start = useRef<{ sizes: NeighbourSizes; pair: Pair } | null>(null);
  const live = useRef<readonly [number, number]>(weights);
  const minPx = kind === "column" ? MIN_COLUMN_PX : MIN_ROW_PX;
  // The sizes of the neighbours, kept current by observers, for the separator's aria values.
  const [sizes, setSizes] = useState({ a: 0, b: 0 });

  useEffect(() => {
    const handle = ref.current;
    if (!handle) return;
    const observer = new ResizeObserver(() => read());
    let watched: Pair | null = null;
    // A pane can remount under a handle that stays (its slot's kind changed): follow the siblings, not the nodes first seen.
    function bind() {
      const pair = pairOf(handle);
      if (pair?.a === watched?.a && pair?.b === watched?.b) return;
      observer.disconnect();
      watched = pair;
      if (pair) {
        observer.observe(pair.a);
        observer.observe(pair.b);
      }
    }
    function read() {
      const pair = pairOf(handle);
      setSizes(pair ? { a: Math.round(sizeOf(pair.a, kind)), b: Math.round(sizeOf(pair.b, kind)) } : { a: 0, b: 0 });
    }
    const mutations = new MutationObserver(() => {
      bind();
      read();
    });
    if (handle.parentElement) mutations.observe(handle.parentElement, { childList: true });
    bind();
    read();
    return () => {
      observer.disconnect();
      mutations.disconnect();
    };
  }, [kind]);

  // Unmounting mid-drag must not leave the grid marked as resizing or the neighbours painted with a half-dragged weight.
  useEffect(
    () => () => {
      const s = start.current;
      if (!s) return;
      start.current = null;
      gridOf(s.pair)?.removeAttribute("data-resizing");
      paintWeights(s.pair, kind, [s.sizes.weightA, s.sizes.weightB]);
    },
    [kind],
  );

  const range = neighbourRange({ sizeA: sizes.a, sizeB: sizes.b, minPx });

  function paint(pair: Pair, next: readonly [number, number]) {
    live.current = next;
    paintWeights(pair, kind, next);
  }

  // The gutter before column `index` is between columns `index - 1` and `index`. A row gutter always sits between row 0 and row 1 of its column.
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
        gridOf(pair)?.setAttribute("data-resizing", kind);
      }}
      onResize={(next) => {
        const s = start.current;
        if (s) paint(s.pair, resizeNeighbours(s.sizes, next));
      }}
      onResizeEnd={(committed) => {
        const s = start.current;
        start.current = null;
        if (!s) return;
        gridOf(s.pair)?.removeAttribute("data-resizing");
        if (committed) commit(live.current);
        else paint(s.pair, [s.sizes.weightA, s.sizes.weightB]);
      }}
      onReset={() => commit([1, 1])}
    />
  );
}

// The maths behind dragging a gutter between two columns or two rows (FUG-320). Sizes are px, weights are the flex-grow
// numbers saved in the layout. Only the two neighbours of the gutter change, their total stays the same, and neither goes
// below its minimum size.

import { clampSize } from "../../kit/resizeModel";
import type { SlotColumn, SlotGridState } from "./types";

export const MIN_COLUMN_PX = 280;
export const MIN_ROW_PX = 160;

/** The weights a layout may hold: a saved layout is not trusted, and a weight near 0 or huge would leave a column with no width or none to its neighbours. */
export const MIN_WEIGHT = 0.05;
export const MAX_WEIGHT = 20;

/**
 * The flex of a column or a row from its weight variable. The grow factor is scaled so the visible weights always add up to
 * more than 1: with a sum below 1, CSS gives the items only that fraction of the free space, so a lone column of weight 0.66
 * would leave a blank strip. The sizes stay proportional to the weights, so the drag maths is unchanged.
 */
export const COLUMN_FLEX_CLASS = "[flex:calc(var(--col-weight)*1000)_1_0%]";
export const ROW_FLEX_CLASS = "[flex:calc(var(--row-weight)*1000)_1_0%]";

/** A weight read from a saved layout or a column: a finite positive number kept in [0.05, 20], or the default 1. */
export function sanitizeWeight(value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value) || value <= 0) return 1;
  return Math.min(Math.max(value, MIN_WEIGHT), MAX_WEIGHT);
}

const round = (n: number): number => Math.round(n * 1000) / 1000;

export interface NeighbourSizes {
  readonly sizeA: number;
  readonly sizeB: number;
  readonly weightA: number;
  readonly weightB: number;
  readonly minPx: number;
}

/** The sizes the leading neighbour may take: each of the two keeps `minPx`. A pair too small for that cannot be dragged. */
export function neighbourRange({ sizeA, sizeB, minPx }: Pick<NeighbourSizes, "sizeA" | "sizeB" | "minPx">): { readonly min: number; readonly max: number } {
  const total = sizeA + sizeB;
  if (total < 2 * minPx) return { min: sizeA, max: sizeA };
  return { min: minPx, max: total - minPx };
}

/** The weights that give the leading neighbour `nextA` px: the pair's weight total is kept, so the other columns do not move. */
export function resizeNeighbours(sizes: NeighbourSizes, nextA: number): readonly [number, number] {
  const weightA = sanitizeWeight(sizes.weightA);
  const weightB = sanitizeWeight(sizes.weightB);
  const total = sizes.sizeA + sizes.sizeB;
  if (total <= 0) return [weightA, weightB];
  const { min, max } = neighbourRange(sizes);
  const a = clampSize(nextA, min, max);
  const weightTotal = weightA + weightB;
  const nextWeightA = (a / total) * weightTotal;
  return [round(nextWeightA), round(weightTotal - nextWeightA)];
}

/** The weight of a row: the column's `heightWeights` apply only while there is one for each slot. */
export function rowWeights(col: SlotColumn): readonly number[] {
  const saved = col.heightWeights;
  return saved && saved.length === col.slots.length ? saved.map(sanitizeWeight) : col.slots.map(() => 1);
}

/** The weights of the two neighbours at `index` and `index + 1` become `next`; any other column or row keeps its weight. */
export function setColumnWeights(state: SlotGridState, index: number, next: readonly [number, number]): SlotGridState {
  const a = state.columns[index];
  const b = state.columns[index + 1];
  if (!a || !b) return state;
  if (a.widthWeight === next[0] && b.widthWeight === next[1]) return state;
  const columns = state.columns.map((col, i) => (i === index ? { ...col, widthWeight: next[0] } : i === index + 1 ? { ...col, widthWeight: next[1] } : col));
  return { ...state, columns };
}

/** The weights of rows `row` and `row + 1` of a column become `next`. */
export function setRowWeights(state: SlotGridState, colIndex: number, row: number, next: readonly [number, number]): SlotGridState {
  const col = state.columns[colIndex];
  if (!col || row < 0 || row + 1 >= col.slots.length) return state;
  const current = rowWeights(col);
  if (current[row] === next[0] && current[row + 1] === next[1]) return state;
  const heightWeights = current.map((w, i) => (i === row ? next[0] : i === row + 1 ? next[1] : w));
  return { ...state, columns: state.columns.map((c, i) => (i === colIndex ? { ...c, heightWeights } : c)) };
}

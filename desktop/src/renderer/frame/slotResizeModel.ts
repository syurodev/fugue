// The maths behind dragging a gutter between two columns or two rows (FUG-320). Sizes are px, weights are the flex-grow
// numbers saved in the layout. Only the two neighbours of the gutter change, their total stays the same, and neither goes
// below its minimum size.

import { clampSize } from "../../kit/resizeModel";
import type { SlotColumn, SlotGridState } from "./types";

export const MIN_COLUMN_PX = 280;
export const MIN_ROW_PX = 160;

/** A weight read from a saved layout or a column: positive and finite, or the default 1. */
export function sanitizeWeight(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) && value > 0 ? value : 1;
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
  const columns = state.columns.map((col, i) => (i === index ? { ...col, widthWeight: next[0] } : i === index + 1 ? { ...col, widthWeight: next[1] } : col));
  return { ...state, columns };
}

/** The weights of rows `row` and `row + 1` of a column become `next`. */
export function setRowWeights(state: SlotGridState, colIndex: number, row: number, next: readonly [number, number]): SlotGridState {
  const col = state.columns[colIndex];
  if (!col || row < 0 || row + 1 >= col.slots.length) return state;
  const heightWeights = rowWeights(col).map((w, i) => (i === row ? next[0] : i === row + 1 ? next[1] : w));
  return { ...state, columns: state.columns.map((c, i) => (i === colIndex ? { ...c, heightWeights } : c)) };
}

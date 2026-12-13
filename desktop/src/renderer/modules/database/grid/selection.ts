// Selection in the result grid (FUG-292): a cell, a range of cells, whole rows or whole columns. The model is pure: the grid view turns pointer
// and key events into these calls and draws what they return. Row numbers are positions in the loaded result, zero-based.

export interface Pos {
  readonly row: number;
  readonly col: number;
}

export type SelectionMode = "cells" | "rows" | "cols";

export interface Selection {
  readonly mode: SelectionMode;
  readonly anchor: Pos;
  readonly focus: Pos;
}

export interface Rect {
  readonly row0: number;
  readonly row1: number;
  readonly col0: number;
  readonly col1: number;
}

export interface Bounds {
  readonly rows: number;
  readonly cols: number;
}

const clamp = (n: number, max: number) => Math.max(0, Math.min(n, Math.max(max - 1, 0)));

/** A click on a cell; with `extend` (Shift) the range runs from the old anchor, whatever the old mode. */
export function clickCell(prev: Selection | null, pos: Pos, extend: boolean): Selection {
  if (extend && prev) return { mode: "cells", anchor: prev.anchor, focus: pos };
  return { mode: "cells", anchor: pos, focus: pos };
}

/** A click on a row number selects the row; with Shift, every row from the anchor row. */
export function clickRow(prev: Selection | null, row: number, extend: boolean): Selection {
  if (extend && prev) return { mode: "rows", anchor: { row: prev.anchor.row, col: 0 }, focus: { row, col: 0 } };
  return { mode: "rows", anchor: { row, col: 0 }, focus: { row, col: 0 } };
}

/** A click on a column's header selects the column; with Shift, every column from the anchor column. */
export function clickColumn(prev: Selection | null, col: number, extend: boolean): Selection {
  if (extend && prev) return { mode: "cols", anchor: { row: 0, col: prev.anchor.col }, focus: { row: 0, col } };
  return { mode: "cols", anchor: { row: 0, col }, focus: { row: 0, col } };
}

export const selectAll = (): Selection => ({ mode: "cols", anchor: { row: 0, col: 0 }, focus: { row: 0, col: Number.MAX_SAFE_INTEGER } });

/** The cells a selection covers, clamped to what the result holds. Null when there is nothing to cover. */
export function rectOf(sel: Selection | null, bounds: Bounds): Rect | null {
  if (!sel || bounds.rows === 0 || bounds.cols === 0) return null;
  const rowOf = (n: number) => clamp(n, bounds.rows);
  const colOf = (n: number) => clamp(n, bounds.cols);
  const [a, b] = [sel.anchor, sel.focus];
  switch (sel.mode) {
    case "rows":
      return { row0: rowOf(Math.min(a.row, b.row)), row1: rowOf(Math.max(a.row, b.row)), col0: 0, col1: bounds.cols - 1 };
    case "cols":
      return { row0: 0, row1: bounds.rows - 1, col0: colOf(Math.min(a.col, b.col)), col1: colOf(Math.max(a.col, b.col)) };
    case "cells":
      return {
        row0: rowOf(Math.min(a.row, b.row)),
        row1: rowOf(Math.max(a.row, b.row)),
        col0: colOf(Math.min(a.col, b.col)),
        col1: colOf(Math.max(a.col, b.col)),
      };
  }
}

export function inRect(rect: Rect | null, row: number, col: number): boolean {
  return rect !== null && row >= rect.row0 && row <= rect.row1 && col >= rect.col0 && col <= rect.col1;
}

/** An arrow key: moves the focus by one cell (the selection becomes that cell), or with Shift extends the range. */
export function moveFocus(prev: Selection | null, dRow: number, dCol: number, extend: boolean, bounds: Bounds): Selection | null {
  if (bounds.rows === 0 || bounds.cols === 0) return null;
  const from = prev?.focus ?? { row: 0, col: 0 };
  const row = clamp(from.row + dRow, bounds.rows);
  const col = clamp(Math.min(from.col, bounds.cols - 1) + dCol, bounds.cols);
  const focus = { row, col };
  if (extend && prev && prev.mode === "cells") return { mode: "cells", anchor: prev.anchor, focus };
  return { mode: "cells", anchor: focus, focus };
}

/** The one cell a selection is: its anchor when the range is a single cell, else null. */
export function singleCell(sel: Selection | null, bounds: Bounds): Pos | null {
  const rect = rectOf(sel, bounds);
  return rect && rect.row0 === rect.row1 && rect.col0 === rect.col1 ? { row: rect.row0, col: rect.col0 } : null;
}

// Sizes of the result grid (FUG-292): fixed row heights, so the rows virtualize without measuring, and column widths that start from
// what the first rows show and that the user can drag.

import type { ResultColumnVM } from "../../../data";
import { cellDisplay } from "./cellDisplay";
import { cellAt } from "./packedRow";
import type { GridRow } from "./pageStore";

export const ROW_HEIGHT = 28;
export const HEADER_HEIGHT = 34;
/** The frozen row-number column. */
export const NUMBER_WIDTH = 64;
export const MIN_COLUMN_WIDTH = 64;
export const MAX_COLUMN_WIDTH = 720;
const SAMPLE_ROWS = 50;
/** An estimate of a character's width in the grid's font; the widths are a starting point the user resizes. */
const CHAR_PX = 7.4;
const TYPE_PX = 6;
const CELL_PADDING_PX = 28;
const HEADER_EXTRA_PX = 40;

export const clampWidth = (w: number): number => Math.max(MIN_COLUMN_WIDTH, Math.min(MAX_COLUMN_WIDTH, Math.round(w)));

/** A width for each column that fits its name and the widest of the first rows, within a sane range. */
export function initialWidths(columns: readonly ResultColumnVM[], rows: readonly GridRow[]): number[] {
  return columns.map((column, i) => {
    // The header shows the name and, smaller, the type.
    const header = Array.from(column.name).length * CHAR_PX + Math.min(Array.from(column.typeName).length, 14) * TYPE_PX + HEADER_EXTRA_PX;
    let chars = 0;
    for (const row of rows.slice(0, SAMPLE_ROWS)) {
      const cell = cellAt(row, i);
      if (cell) chars = Math.max(chars, Array.from(cellDisplay(cell).text).length);
    }
    return clampWidth(Math.max(header, chars * CHAR_PX + CELL_PADDING_PX));
  });
}

/** Left edge of each column and the total: offsets[i] is where column i starts. */
export function offsetsOf(widths: readonly number[]): { readonly offsets: readonly number[]; readonly total: number } {
  const offsets: number[] = [];
  let at = 0;
  for (const w of widths) {
    offsets.push(at);
    at += w;
  }
  return { offsets, total: at };
}

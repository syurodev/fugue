// Result rows stored compactly (FUG-292). A full table is 1.5 million cells; a JavaScript object, or even a string, per cell is what filled the
// heap (about 150 bytes a cell as objects) and what a major GC had to walk during a scroll. A page of rows is instead three typed arrays: the
// cells' UTF-8 bytes end to end, where each cell starts, and one byte per cell for its kind and whether it is cut. Typed arrays keep their bytes
// outside the garbage-collected heap, so the collector sees a handful of objects per page. A cell becomes text only when it is shown, copied or
// opened. The few lengths that differ from the text (a cut value, a binary value's size) are kept in a small map. A page is never changed
// after it is made, and a row is a small view of one page.

import type { CellKind, CellVM } from "../../../data";
import { type CellDisplay, displayOf } from "./cellDisplay";

const KINDS: readonly CellKind[] = ["null", "bool", "int", "big_int", "decimal", "float", "text", "binary", "date", "time", "timestamp", "json", "other"];
const KIND_CODE: Readonly<Record<CellKind, number>> = Object.fromEntries(KINDS.map((k, i) => [k, i])) as Record<CellKind, number>;
const KIND_MASK = 0x0f;
const CUT = 0x10;

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8");

interface PackedPage {
  readonly cols: number;
  /** The bytes of every cell's text, end to end; a NULL has none. */
  readonly bytes: Uint8Array;
  /** `starts[i]` is where cell i (row-major) begins; one more entry ends the last. */
  readonly starts: Uint32Array;
  /** Kind code in the low bits, the cut flag above them. */
  readonly flags: Uint8Array;
  /** Lengths that are not the text's own, by cell index: a cut value's size on the server, a binary value's size. */
  readonly lengths: ReadonlyMap<number, number>;
}

/** One row: a view of its page. */
export interface PackedRow {
  readonly page: PackedPage;
  readonly index: number;
}

/** The bytes of `s` in UTF-8, counted without making them. A lone surrogate is written as U+FFFD (three bytes), as the encoder does. */
export function utf8Length(s: string): number {
  let n = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c < 0x80) n += 1;
    else if (c < 0x800) n += 2;
    else if (c >= 0xd800 && c <= 0xdbff && i + 1 < s.length && (s.charCodeAt(i + 1) & 0xfc00) === 0xdc00) {
      n += 4;
      i++;
    } else n += 3;
  }
  return n;
}

/** Packs the rows of one page (every row has the same columns). */
export function packRows(rows: readonly (readonly CellVM[])[]): PackedRow[] {
  const cols = rows[0]?.length ?? 0;
  const count = rows.length * cols;
  const starts = new Uint32Array(count + 1);
  const flags = new Uint8Array(count);
  const lengths = new Map<number, number>();
  let total = 0;
  for (let r = 0; r < rows.length; r++) {
    for (let c = 0; c < cols; c++) {
      const cell = rows[r]?.[c];
      const at = r * cols + c;
      starts[at] = total;
      if (!cell) continue;
      flags[at] = (KIND_CODE[cell.kind] ?? KIND_CODE.other) | (cell.truncated ? CUT : 0);
      if (cell.kind !== "null") total += utf8Length(cell.text);
      if (cell.truncated || cell.kind === "binary") lengths.set(at, cell.length);
    }
  }
  starts[count] = total;
  const bytes = new Uint8Array(total);
  for (let r = 0; r < rows.length; r++) {
    for (let c = 0; c < cols; c++) {
      const cell = rows[r]?.[c];
      if (!cell || cell.kind === "null" || cell.text === "") continue;
      // Bounded to this cell's own bytes: whatever the count above said, the encoder cannot write into the next cell.
      encoder.encodeInto(cell.text, bytes.subarray(starts[r * cols + c] as number, starts[r * cols + c + 1] as number));
    }
  }
  const page: PackedPage = { cols, bytes, starts, flags, lengths };
  return rows.map((_, index) => ({ page, index }));
}

/** The cell at a column, built when it is needed. */
export function cellAt(row: PackedRow, col: number): CellVM | undefined {
  const { page } = row;
  if (col < 0 || col >= page.cols) return undefined;
  const at = row.index * page.cols + col;
  const flag = page.flags[at] as number;
  const kind = KINDS[flag & KIND_MASK] ?? "other";
  const from = page.starts[at] as number;
  const to = page.starts[at + 1] as number;
  const text = kind === "null" || to === from ? "" : decoder.decode(page.bytes.subarray(from, to));
  const length = kind === "null" ? 0 : (page.lengths.get(at) ?? (kind === "bool" || kind === "int" ? 0 : to - from));
  return { kind, text, length, truncated: (flag & CUT) !== 0 };
}

/** Every cell of a row, for the few callers that need the whole row (copy, a foreign key's values). */
export function unpackRow(row: PackedRow): CellVM[] {
  const out: CellVM[] = [];
  for (let i = 0; i < row.page.cols; i++) out.push(cellAt(row, i) as CellVM);
  return out;
}

/** What the grid draws for a cell, made straight from the packed bytes: no cell object in between. */
export function displayAt(row: PackedRow, col: number): CellDisplay | undefined {
  const { page } = row;
  if (col < 0 || col >= page.cols) return undefined;
  const at = row.index * page.cols + col;
  const flag = page.flags[at] as number;
  const kind = KINDS[flag & KIND_MASK] ?? "other";
  const from = page.starts[at] as number;
  const to = page.starts[at + 1] as number;
  const text = kind === "null" || to === from ? "" : decoder.decode(page.bytes.subarray(from, to));
  return displayOf(kind, text, page.lengths.get(at) ?? to - from, (flag & CUT) !== 0);
}

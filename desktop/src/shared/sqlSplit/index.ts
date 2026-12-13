// Statement splitting for the SQL editor (FUG-293). The same tokenizer rules as the host's classifier, so the statement the editor
// highlights and runs at the cursor is the one the host sees. The client never classifies: the host decides what a statement is and
// whether it needs the prod warning. The table of cases is shared with the Go side (internal/database/classify/testdata).

import { type RawStatement, type SqlDialect, scan } from "./scanner";

export type { SqlDialect } from "./scanner";

/** One statement of a text. Offsets count UTF-16 code units, as the editor does; `text` is `sql.slice(start, end)`, without its semicolon. */
export interface SqlStatement {
  readonly text: string;
  readonly start: number;
  readonly end: number;
  /** The scanner could not prove how the server reads it (an unclosed quote or comment, a readings split, a byte whose meaning depends on the character set). */
  readonly flagged: boolean;
}

const encoder = new TextEncoder();

/** For each byte offset of the UTF-8 text, the UTF-16 offset of the character that byte belongs to. */
function charOffsets(sql: string, byteLength: number): Uint32Array {
  const map = new Uint32Array(byteLength + 1);
  let byte = 0;
  let unit = 0;
  for (const ch of sql) {
    const point = ch.codePointAt(0) ?? 0;
    const bytes = point < 0x80 ? 1 : point < 0x800 ? 2 : point < 0x10000 ? 3 : 4;
    for (let i = 0; i < bytes; i++) map[byte + i] = unit;
    byte += bytes;
    unit += ch.length;
  }
  map[byte] = unit;
  return map;
}

const kept = (r: RawStatement): boolean => r.hasToken || r.exec;

/** The statements of `sql`: text that holds only white space and comments yields none. */
export function splitStatements(sql: string, dialect: SqlDialect): SqlStatement[] {
  if (sql === "") return [];
  const bytes = encoder.encode(sql);
  const at = charOffsets(sql, bytes.length);
  const out: SqlStatement[] = [];
  for (const raw of scan(bytes, dialect)) {
    if (!kept(raw)) continue;
    const start = at[raw.start] ?? sql.length;
    const end = at[raw.end] ?? sql.length;
    out.push({ text: sql.slice(start, end), start, end, flagged: raw.bad });
  }
  return out;
}

/**
 * The statement the caret is in, or the one just before it when the caret is in the blank or comment text after a semicolon, or the first
 * one when the caret is before everything. Null when the text holds no statement.
 */
export function statementAt(statements: readonly SqlStatement[], caret: number): SqlStatement | null {
  let before: SqlStatement | null = null;
  for (const s of statements) {
    if (caret >= s.start && caret <= s.end) return s;
    if (s.end < caret) before = s;
    else break;
  }
  return before ?? statements[0] ?? null;
}

/** What a run sends: the selection when there is one, else the statement at the caret. `range` is where it is in the text. */
export interface RunTarget {
  readonly text: string;
  readonly from: number;
  readonly to: number;
}

/** The text to run for a selection `[from, to)` (empty when `from === to`) and a caret: null when there is nothing to run. */
export function runTarget(sql: string, dialect: SqlDialect, selection: { readonly from: number; readonly to: number }): RunTarget | null {
  if (selection.to > selection.from) {
    const text = sql.slice(selection.from, selection.to);
    return text.trim() === "" ? null : { text, from: selection.from, to: selection.to };
  }
  const found = statementAt(splitStatements(sql, dialect), selection.from);
  return found ? { text: found.text, from: found.start, to: found.end } : null;
}

/** The host counts offsets in UTF-8 bytes. This converts one in `sql` to the UTF-16 offset the editor uses; an offset past the end is the end. */
export function byteOffsetMap(sql: string): (byteOffset: number) => number {
  const bytes = encoder.encode(sql);
  const at = charOffsets(sql, bytes.length);
  return (byteOffset) => at[Math.min(Math.max(Math.trunc(byteOffset), 0), bytes.length)] ?? sql.length;
}

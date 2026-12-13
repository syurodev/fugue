// Copy from the result grid (FUG-292): TSV, CSV, JSON, Markdown and SQL INSERT. Text formats only: there is no HTML copy, so a cell can never
// reach the clipboard as markup. The rules follow the host's own export writers (internal/database/export_format.go) so that a copied
// CSV and an exported one read the same in a spreadsheet: a cell that starts like a formula gets a leading quote, a number is left alone,
// and NULL is an empty field in the text formats, null in JSON and the word NULL in Markdown and SQL.

import type { CellVM } from "../../../data";
import type { DbSqlDialect } from "../engines";
import { isNumericKind } from "./cellDisplay";
import { unpackRow } from "./packedRow";
import type { GridRow } from "./pageStore";
import type { Rect } from "./selection";

export type CopyFormat = "tsv" | "csv" | "json" | "markdown" | "sql";

export const COPY_FORMATS: readonly { readonly id: CopyFormat; readonly label: string }[] = [
  { id: "tsv", label: "TSV" },
  { id: "csv", label: "CSV" },
  { id: "json", label: "JSON" },
  { id: "markdown", label: "Markdown" },
  { id: "sql", label: "SQL INSERT" },
];

export interface CopySource {
  readonly columns: readonly { readonly name: string }[];
  readonly rows: readonly GridRow[];
  readonly rect: Rect;
  /** The table an INSERT names, as `[schema, name]`; null when the result is not one table's rows (SQL INSERT is then not offered). */
  readonly table: readonly string[] | null;
  readonly dialect: DbSqlDialect;
  /** The session's string literals do not escape a backslash (MySQL NO_BACKSLASH_ESCAPES). */
  readonly noBackslashEscapes?: boolean;
}

export interface CopyResult {
  readonly text: string;
  /** Cells in the copy that the grid holds only in part: the copy has what was loaded, and the viewer reads the whole. */
  readonly cutCells: number;
}

const FORMULA_START = "=+-@\t\r";
const DECIMAL = /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?$/;

/** A cell a spreadsheet could run as a formula gets a leading quote; a plain number does not (a quote would make it text). */
export function neutralize(cell: Pick<CellVM, "kind">, text: string): string {
  if (text === "" || !FORMULA_START.includes(text.charAt(0))) return text;
  if (isNumericKind(cell.kind) && DECIMAL.test(text)) return text;
  return `'${text}`;
}

const TEXT_CELL = { kind: "text" } as const;

/** The text of a cell in the text formats: empty for NULL. */
export function cellText(cell: CellVM): string {
  return cell.kind === "null" ? "" : cell.text;
}

const tsvEscape = (s: string) => s.replaceAll("\\", "\\\\").replaceAll("\t", "\\t").replaceAll("\n", "\\n").replaceAll("\r", "\\r");
const csvField = (s: string) => (/[",\r\n]/.test(s) ? `"${s.replaceAll('"', '""')}"` : s);
const MARKDOWN: Readonly<Record<string, string>> = {
  "\\": "\\\\",
  "|": "\\|",
  "<": "&lt;",
  "&": "&amp;",
  "[": "\\[",
  "]": "\\]",
  "!": "\\!",
  "`": "\\`",
};
// One pass, so the "&" of an entity this writes is not escaped again.
const markdownEscape = (s: string) => s.replaceAll(/\r\n|[\r\n]|[\\|<&[\]!`]/g, (m) => (m.length === 1 && m in MARKDOWN ? (MARKDOWN[m] as string) : "<br>"));

/** Distinct JSON keys: a repeated column name gets `_2`, `_3`, ... unless that name is taken. */
export function jsonKeys(names: readonly string[]): string[] {
  const used = new Set(names);
  const taken = new Set<string>();
  return names.map((name) => {
    let key = name;
    for (let n = 2; taken.has(key); n++) {
      const candidate = `${name}_${n}`;
      if (!taken.has(candidate) && !used.has(candidate)) key = candidate;
    }
    taken.add(key);
    return key;
  });
}

function jsonLiteral(cell: CellVM): string {
  if (cell.kind === "null") return "null";
  if (cell.kind === "bool" || cell.kind === "int") return cell.text;
  return JSON.stringify(cell.text);
}

function sqlLiteral(cell: CellVM, dialect: DbSqlDialect, noBackslash: boolean): string {
  switch (cell.kind) {
    case "null":
      return "NULL";
    case "bool":
      return dialect.boolLiteral(cell.text === "true");
    case "int":
      return cell.text;
    case "binary":
      return dialect.binaryLiteral(cell.text);
    case "big_int":
    case "decimal":
    case "float":
      return DECIMAL.test(cell.text) ? cell.text : dialect.stringLiteral(cell.text, noBackslash);
    default:
      return dialect.stringLiteral(cell.text, noBackslash);
  }
}

/** One cell as plain text, for the copy of a single cell: the value as it is, with no escaping. */
export function copyCellText(cell: CellVM): string {
  return cellText(cell);
}

export function copyAs(format: CopyFormat, src: CopySource): CopyResult {
  const { rect } = src;
  const cols = src.columns.slice(rect.col0, rect.col1 + 1);
  const rows = src.rows.slice(rect.row0, rect.row1 + 1).map((r) => unpackRow(r).slice(rect.col0, rect.col1 + 1));
  const cutCells = rows.reduce((n, r) => n + r.filter((c) => c.truncated).length, 0);
  const names = cols.map((c) => c.name);
  const lines: string[] = [];
  switch (format) {
    case "tsv":
      lines.push(names.map((n) => tsvEscape(neutralize(TEXT_CELL, n))).join("\t"));
      for (const r of rows) lines.push(r.map((c) => tsvEscape(neutralize(c, cellText(c)))).join("\t"));
      break;
    case "csv":
      lines.push(names.map((n) => csvField(neutralize(TEXT_CELL, n))).join(","));
      for (const r of rows) lines.push(r.map((c) => csvField(neutralize(c, cellText(c)))).join(","));
      break;
    case "markdown":
      lines.push(`| ${names.map(markdownEscape).join(" | ")} |`, `| ${names.map(() => "---").join(" | ")} |`);
      for (const r of rows) lines.push(`| ${r.map((c) => (c.kind === "null" ? "NULL" : markdownEscape(cellText(c)))).join(" | ")} |`);
      break;
    case "json": {
      const keys = jsonKeys(names).map((k) => JSON.stringify(k));
      const objects = rows.map((r) => `{${r.map((c, i) => `${keys[i]}:${jsonLiteral(c)}`).join(",")}}`);
      return { text: objects.length === 0 ? "[]\n" : `[\n${objects.join(",\n")}\n]\n`, cutCells };
    }
    case "sql": {
      const target = (src.table ?? []).map(src.dialect.quoteIdentifier).join(".");
      const head = `INSERT INTO ${target} (${names.map(src.dialect.quoteIdentifier).join(", ")}) VALUES (`;
      for (const r of rows) lines.push(`${head}${r.map((c) => sqlLiteral(c, src.dialect, src.noBackslashEscapes ?? false)).join(", ")});`);
      break;
    }
  }
  return { text: `${lines.join("\n")}\n`, cutCells };
}

// How one cell is drawn in the result grid (FUG-292). A cell is untrusted text from a server: it is shown as text only, with every control
// and bidi character made visible (visibleText), never as markup and never as a link. NULL is told apart from an empty string by its
// tone and its words, so a text cell that holds the word NULL is not mistaken for a missing value.

import { type CellKind, type CellVM, hasHiddenCharacters, visibleText } from "../../../data";

/** The most characters one cell shows; the full value is one click away in the cell viewer. */
export const CELL_SHOWN_MAX = 300;

export type CellTone = "null" | "empty" | "normal";

export interface CellDisplay {
  readonly kind: CellKind;
  readonly text: string;
  readonly tone: CellTone;
  /** Numbers line up on the right. */
  readonly numeric: boolean;
  /** The value held a hidden character, shown as <U+XXXX>. */
  readonly flagged: boolean;
  /** The grid holds only part of the value: the marker invites the viewer, which reads it whole. */
  readonly cut: boolean;
}

const NUMERIC: ReadonlySet<CellKind> = new Set(["int", "big_int", "decimal", "float"]);

export const isNumericKind = (kind: CellKind): boolean => NUMERIC.has(kind);

/** True for a kind whose cell the viewer lays out as JSON. */
export const isJsonKind = (kind: CellKind): boolean => kind === "json";

export function cellDisplay(cell: CellVM): CellDisplay {
  return displayOf(cell.kind, cell.text, cell.length, cell.truncated);
}

/** The display of a cell given as its parts, so a packed cell need not become an object first. */
export function displayOf(kind: CellKind, text: string, length: number, truncated: boolean): CellDisplay {
  if (kind === "null") return { kind, text: "NULL", tone: "null", numeric: false, flagged: false, cut: false };
  if (kind === "binary") {
    const more = length > text.length / 2 ? "\u2026" : "";
    return { kind, text: `0x${text.toUpperCase()}${more} \u00b7 ${length} B`, tone: "normal", numeric: false, flagged: false, cut: truncated };
  }
  if (text === "" && kind === "text") return { kind, text: "empty", tone: "empty", numeric: false, flagged: false, cut: false };
  const flagged = hasHiddenCharacters(text);
  // Up to the limit in UTF-16 units is up to the limit in characters: the common short cell needs no cut and no escape.
  const short = text.length <= CELL_SHOWN_MAX;
  const shown = short && !flagged ? text : visibleText(text, CELL_SHOWN_MAX);
  const clipped = !short && Array.from(text).length > CELL_SHOWN_MAX;
  return { kind, text: truncated && !clipped ? `${shown}\u2026` : shown, tone: "normal", numeric: isNumericKind(kind), flagged, cut: truncated || clipped };
}

/** A cell the viewer has more of than the grid shows: cut by the host, or longer than one grid line. */
export const needsViewer = (cell: CellVM): boolean => cell.kind === "json" || cell.kind === "binary" || cellDisplay(cell).cut || cell.text.includes("\n");

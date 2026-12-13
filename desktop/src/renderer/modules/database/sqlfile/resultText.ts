// The words of the result tabs (FUG-293), apart from the view so a test can read them.

import type { RunResultVM } from "../../../data";

const fmt = (n: number) => n.toLocaleString("en-US");

/** What a statement without rows did, in one line. */
export function noRowsLine(r: RunResultVM): string {
  if (r.rowsAffected === null) return "The statement ran.";
  return `${fmt(r.rowsAffected)} ${r.rowsAffected === 1 ? "row" : "rows"} affected.`;
}

export const WARNING_TEXT: Readonly<Record<string, string>> = {
  no_where: "No WHERE clause: it applied to every row.",
};

/** The remarks the host put on a result that this app has words for; an unknown one is left out. */
export function warningLines(r: RunResultVM): string[] {
  return r.warnings.flatMap((w) => (WARNING_TEXT[w] ? [WARNING_TEXT[w]] : []));
}

export const CURSOR_NOTE = "Only the rows of the first page are kept for this result. Run the statement again to read more.";

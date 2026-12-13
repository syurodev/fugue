// SQL made safe to show (FUG-293). A statement can come from someone else's file or from the history, and a bidi override or a zero-width
// character in it can show a different statement than the one that runs (Trojan Source). Every control and format character is shown as
// `<U+XXXX>`; a line break and a tab stay, since SQL is laid out with them.

import { visibleText } from "../../../data";

/** `sql` with every hidden character made visible, lines and tabs kept, nothing cut. */
export function visibleSql(sql: string): string {
  return sql
    .split(/(\n|\t)/)
    .map((part) => (part === "\n" || part === "\t" ? part : visibleText(part, Number.MAX_SAFE_INTEGER)))
    .join("");
}

/** True when the text holds a character that `visibleSql` changes. */
export const hasHiddenSql = (sql: string): boolean => visibleSql(sql) !== sql;

// Roving focus and the tree keys of the Database tree (FUG-291): arrows, Home and End move; Right and Left open, close and climb;
// Enter and Space open or close. The rows a keyboard can reach are the ones that are items, not the status lines.

import { type KeyboardEvent, useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { DbTreeRow } from "./model/databaseTree";
import { databaseViewStore } from "./viewStore";

const isItem = (row: DbTreeRow) => row.kind !== "status" && row.kind !== "group";
const isExpandable = (row: DbTreeRow): row is Extract<DbTreeRow, { expanded: boolean }> =>
  "expanded" in row && (row.kind !== "connection" || row.expandable) && (row.kind !== "schema" || row.schema.accessible);

export function useDbTreeNav(rows: readonly DbTreeRow[], activate: (row: DbTreeRow) => void) {
  const rootRef = useRef<HTMLDivElement>(null);
  const [focusKey, setFocusKey] = useState<string | undefined>(undefined);
  const [pending, setPending] = useState<string | undefined>(undefined);
  const [anchor, setAnchor] = useState<{ readonly key: string; readonly nonce: number } | undefined>(undefined);
  const items = useMemo(() => rows.filter(isItem), [rows]);
  const current = items.some((r) => r.key === focusKey) ? focusKey : items[0]?.key;

  // A row that is not drawn yet is scrolled to, then focused once it is.
  useEffect(() => {
    if (pending === undefined) return;
    const el = rootRef.current?.querySelector<HTMLElement>(`[data-row-key="${CSS.escape(pending)}"]`);
    if (!el) return;
    el.focus();
    setPending(undefined);
  });

  const moveTo = useCallback((row: DbTreeRow | undefined) => {
    if (!row) return;
    setFocusKey(row.key);
    setPending(row.key);
    setAnchor((a) => ({ key: row.key, nonce: (a?.nonce ?? 0) + 1 }));
  }, []);

  const toggle = useCallback((row: DbTreeRow) => {
    setFocusKey(row.key);
    databaseViewStore.getState().toggle(row.key);
  }, []);

  const onKeyDown = useCallback(
    (event: KeyboardEvent<HTMLElement>, row: DbTreeRow) => {
      if (event.nativeEvent.isComposing || !isItem(row)) return;
      const at = items.findIndex((r) => r.key === row.key);
      const expandable = isExpandable(row);
      const handled = (fn: () => void) => {
        event.preventDefault();
        fn();
      };
      switch (event.key) {
        case "ArrowDown":
          return handled(() => moveTo(items[at + 1]));
        case "ArrowUp":
          return handled(() => moveTo(items[at - 1]));
        case "Home":
          return handled(() => moveTo(items[0]));
        case "End":
          return handled(() => moveTo(items.at(-1)));
        case "ArrowRight":
          return handled(() => (expandable && !row.expanded ? toggle(row) : expandable ? moveTo(items[at + 1]) : undefined));
        case "ArrowLeft":
          return handled(() => (expandable && row.expanded ? toggle(row) : moveTo(items.slice(0, at).findLast((r) => r.depth < row.depth))));
        case "Enter":
        case " ":
          return handled(() => activate(row));
      }
    },
    [items, moveTo, toggle, activate],
  );

  return { rootRef, focusKey: current, anchor, toggle, onKeyDown };
}

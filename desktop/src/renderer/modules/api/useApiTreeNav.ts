// Roving focus and the tree keys of the API tree (FUG-351): arrows, Home and End move; Right and Left open, close and climb; Enter
// opens a request in the slot or a folder's node; F2 renames; Delete asks to delete. Nothing is handled while an input method is
// composing (Telex, IBus): the key then belongs to the composition.

import { type KeyboardEvent, useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ApiTreeRow } from "./model/tree";
import { apiViewStore } from "./viewStore";

export interface TreeNavHandlers {
  readonly activate: (row: ApiTreeRow) => void;
  readonly rename: (row: Extract<ApiTreeRow, { kind: "request" }>) => void;
  readonly remove: (row: Extract<ApiTreeRow, { kind: "request" }>) => void;
}

export function useApiTreeNav(rows: readonly ApiTreeRow[], handlers: TreeNavHandlers) {
  const rootRef = useRef<HTMLDivElement>(null);
  const [focusKey, setFocusKey] = useState<string | undefined>(undefined);
  const [pending, setPending] = useState<string | undefined>(undefined);
  const [anchor, setAnchor] = useState<{ readonly key: string; readonly nonce: number } | undefined>(undefined);
  const current = rows.some((r) => r.key === focusKey) ? focusKey : rows[0]?.key;

  // A row that is not drawn yet is scrolled to, then focused once it is.
  useEffect(() => {
    if (pending === undefined) return;
    const el = rootRef.current?.querySelector<HTMLElement>(`[data-row-key="${CSS.escape(pending)}"]`);
    if (!el) return;
    el.focus();
    setPending(undefined);
  });

  const moveTo = useCallback((row: ApiTreeRow | undefined) => {
    if (!row) return;
    setFocusKey(row.key);
    setPending(row.key);
    setAnchor((a) => ({ key: row.key, nonce: (a?.nonce ?? 0) + 1 }));
  }, []);

  const toggle = useCallback((row: ApiTreeRow) => {
    setFocusKey(row.key);
    apiViewStore.getState().toggle(row.path);
  }, []);

  const onKeyDown = useMemo(
    () => (event: KeyboardEvent<HTMLElement>, row: ApiTreeRow) => {
      // Keys typed into the rename field are the field's own.
      if (event.nativeEvent.isComposing || event.target instanceof HTMLInputElement) return;
      const at = rows.findIndex((r) => r.key === row.key);
      const handled = (fn: () => void) => {
        event.preventDefault();
        fn();
      };
      const folder = row.kind === "folder" ? row : undefined;
      switch (event.key) {
        case "ArrowDown":
          return handled(() => moveTo(rows[at + 1]));
        case "ArrowUp":
          return handled(() => moveTo(rows[at - 1]));
        case "Home":
          return handled(() => moveTo(rows[0]));
        case "End":
          return handled(() => moveTo(rows.at(-1)));
        case "ArrowRight":
          return handled(() => (folder && !folder.expanded ? toggle(row) : folder ? moveTo(rows[at + 1]) : undefined));
        case "ArrowLeft":
          return handled(() => (folder?.expanded ? toggle(row) : moveTo(rows.slice(0, at).findLast((r) => r.depth < row.depth))));
        case "Enter":
        case " ":
          return handled(() => handlers.activate(row));
        case "F2":
          if (row.kind === "request") {
            const request = row;
            return handled(() => handlers.rename(request));
          }
          return;
        case "Delete":
          if (row.kind === "request") {
            const request = row;
            return handled(() => handlers.remove(request));
          }
          return;
      }
    },
    [rows, moveTo, toggle, handlers],
  );

  return { rootRef, focusKey: current, anchor, toggle, onKeyDown, moveTo };
}

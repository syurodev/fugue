// The state both workspace dialogs keep for their folder list: the rows, and
// the handlers the list calls. The dialog owns the submit; this owns the rows.
// A ref holds the latest rows so a handler can answer (for example with the
// error of a refused path) from the same value it changed, without waiting
// for a render.

import { useCallback, useMemo, useRef, useState } from "react";
import type { RootAccess } from "../../data";
import { addFolder, confirmRemove, type FolderRow, keepRow, patchRow, requestRemove, undoRemove } from "./folderRows";

export interface FolderRowsHandlers {
  readonly onAddPath: (path: string) => string | null;
  readonly onRename: (key: string, name: string) => void;
  readonly onAccess: (key: string, access: RootAccess) => void;
  readonly onRemove: (key: string) => void;
  readonly onConfirmRemove: (key: string) => void;
  readonly onKeep: (key: string) => void;
  readonly onUndo: (key: string) => void;
}

export interface FolderRowsState {
  readonly rows: readonly FolderRow[];
  /** The rows as of now, also between renders. */
  readonly current: () => readonly FolderRow[];
  readonly update: (change: (rows: readonly FolderRow[]) => readonly FolderRow[]) => void;
  readonly handlers: FolderRowsHandlers;
}

export function useFolderRows(initial: () => readonly FolderRow[]): FolderRowsState {
  const [rows, setRows] = useState<readonly FolderRow[]>(initial);
  const latest = useRef(rows);

  const update = useCallback((change: (rows: readonly FolderRow[]) => readonly FolderRow[]) => {
    latest.current = change(latest.current);
    setRows(latest.current);
  }, []);
  const current = useCallback(() => latest.current, []);

  const handlers = useMemo<FolderRowsHandlers>(
    () => ({
      onAddPath: (path) => {
        const result = addFolder(latest.current, path);
        if (result.ok) {
          update(() => result.rows);
          return null;
        }
        // The row that already holds the path says so on its own line.
        if (result.duplicateOf) update((rows) => patchRow(rows, result.duplicateOf ?? "", { error: result.error }));
        return result.error;
      },
      onRename: (key, name) => update((rows) => patchRow(rows, key, { name, error: null })),
      onAccess: (key, access) => update((rows) => patchRow(rows, key, { access, error: null })),
      onRemove: (key) => update((rows) => requestRemove(rows, key)),
      onConfirmRemove: (key) => update((rows) => confirmRemove(rows, key)),
      onKeep: (key) => update((rows) => keepRow(rows, key)),
      onUndo: (key) => update((rows) => undoRemove(rows, key)),
    }),
    [update],
  );

  return { rows, current, update, handlers };
}

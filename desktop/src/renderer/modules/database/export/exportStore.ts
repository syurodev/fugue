// What the export sheet is asked to export (FUG-306). A small store of its own, so the tree's menu and the result grid open the same
// sheet without props through the frame: `openExport(target)` is the hook the grid calls.

import { useStore } from "zustand";
import { createStore } from "zustand/vanilla";
import type { ExportTarget } from "./exportModel";

interface ExportRequestState {
  readonly target: ExportTarget | null;
  readonly open: (target: ExportTarget) => void;
  readonly close: () => void;
}

export const exportRequestStore = createStore<ExportRequestState>()((set) => ({
  target: null,
  open: (target) => set({ target }),
  close: () => set({ target: null }),
}));

/** Opens the export sheet for a result or a table. The sheet is mounted by the Database slot. */
export const openExport = (target: ExportTarget): void => exportRequestStore.getState().open(target);

export const useExportTarget = (): ExportTarget | null => useStore(exportRequestStore, (s) => s.target);

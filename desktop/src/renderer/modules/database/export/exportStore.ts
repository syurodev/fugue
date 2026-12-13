// What the export sheet is asked to export (FUG-306). A small store of its own, so the tree's menu and the result grid open the same
// sheet without props through the frame: `openExport(target)` is the hook the grid calls.

import { useEffect, useId, useSyncExternalStore } from "react";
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

// The sheet is mounted by the Database slot and by every SQL file (a result of a query exports from the File slot). With both on screen only the
// one that mounted first draws it, so the user never sees two sheets over each other.
const hosts: string[] = [];
const hostListeners = new Set<() => void>();
const notifyHosts = () => {
  for (const l of [...hostListeners]) l();
};

/** True for the mounted host that draws the sheet. */
export function useIsExportHost(): boolean {
  const id = useId();
  useEffect(() => {
    hosts.push(id);
    notifyHosts();
    return () => {
      hosts.splice(hosts.indexOf(id), 1);
      notifyHosts();
    };
  }, [id]);
  return useSyncExternalStore(
    (listener) => {
      hostListeners.add(listener);
      return () => void hostListeners.delete(listener);
    },
    () => hosts[0] === id,
    // Rendered on a server (the tests render to markup): the host that renders is the one that draws.
    () => true,
  );
}

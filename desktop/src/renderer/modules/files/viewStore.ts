// The Files rail's UI state: which workspaces, roots and folders are open, and whether ignored entries show. It lives
// here, not in the sidebar, so leaving the rail and coming back finds the tree as it was.

import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";
import { dirKey, rootKey, type TreeView } from "./filesModel";

export interface FilesViewState extends TreeView {
  /** `current` is whether the workspace shows open now, so a toggle of a default-open one closes it. */
  toggleWorkspace(workspaceId: string, current: boolean): void;
  toggleRoot(workspaceId: string, rootName: string): void;
  toggleDir(workspaceId: string, rootName: string, path: string): void;
  setShowIgnored(show: boolean): void;
}

export type FilesViewStore = StoreApi<FilesViewState>;

function flip(set: ReadonlySet<string>, key: string): ReadonlySet<string> {
  const next = new Set(set);
  if (!next.delete(key)) next.add(key);
  return next;
}

export function createFilesViewStore(): FilesViewStore {
  return createStore<FilesViewState>()((set) => ({
    workspaceOpen: {},
    rootsClosed: new Set<string>(),
    dirsOpen: new Set<string>(),
    showIgnored: false,
    toggleWorkspace: (workspaceId, current) => set((s) => ({ workspaceOpen: { ...s.workspaceOpen, [workspaceId]: !current } })),
    toggleRoot: (workspaceId, rootName) => set((s) => ({ rootsClosed: flip(s.rootsClosed, rootKey(workspaceId, rootName)) })),
    toggleDir: (workspaceId, rootName, path) => set((s) => ({ dirsOpen: flip(s.dirsOpen, dirKey(workspaceId, rootName, path)) })),
    setShowIgnored: (showIgnored) => set({ showIgnored }),
  }));
}

export const filesViewStore: FilesViewStore = createFilesViewStore();

export function useFilesView<T>(select: (state: FilesViewState) => T): T {
  return useStore(filesViewStore, select);
}

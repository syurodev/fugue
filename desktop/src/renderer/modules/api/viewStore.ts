// The API module's UI state (FUG-351): what the slot shows, which folders are open, the search text and the row being renamed.
// Module-local, so the sidebar (the tree) and the slot (the workbench) agree without props through the frame. Nothing from the
// host is copied in: the tree reads the collection through the data hooks.

import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";

export type ApiSelection =
  | { readonly kind: "request"; readonly path: string }
  | { readonly kind: "environments" }
  | { readonly kind: "import"; readonly source: "curl" };

export interface ApiViewState {
  /** The workspace whose collection the tree lists; set by the sidebar, "" until then. */
  readonly workspaceId: string;
  readonly selection: ApiSelection | null;
  /** The paths of the open folders. */
  readonly expanded: ReadonlySet<string>;
  readonly query: string;
  /** Folders the user made that hold no request yet: a folder exists on disk once a request is saved in it. */
  readonly draftFolders: ReadonlySet<string>;
  /** The path of the request whose name is being edited in the tree. */
  readonly renaming: string | null;
  setWorkspace(workspaceId: string): void;
  select(selection: ApiSelection | null): void;
  setQuery(query: string): void;
  toggle(path: string): void;
  open(path: string): void;
  addDraftFolder(path: string): void;
  /** Forgets the drafts the host now lists. */
  pruneDraftFolders(listed: ReadonlySet<string>): void;
  startRename(path: string): void;
  stopRename(): void;
  /** The selected request moved or was renamed to a new path. */
  followRequest(from: string, to: string): void;
}

export type ApiViewStore = StoreApi<ApiViewState>;

export function createApiViewStore(): ApiViewStore {
  return createStore<ApiViewState>()((set) => ({
    workspaceId: "",
    selection: null,
    expanded: new Set<string>(),
    query: "",
    draftFolders: new Set<string>(),
    renaming: null,
    setWorkspace: (workspaceId) =>
      set((s) =>
        s.workspaceId === workspaceId ? s : { workspaceId, selection: null, expanded: new Set(), query: "", draftFolders: new Set(), renaming: null },
      ),
    select: (selection) => set({ selection }),
    setQuery: (query) => set({ query }),
    toggle: (path) =>
      set((s) => {
        const expanded = new Set(s.expanded);
        if (!expanded.delete(path)) expanded.add(path);
        return { expanded };
      }),
    open: (path) => set((s) => (s.expanded.has(path) ? s : { expanded: new Set(s.expanded).add(path) })),
    addDraftFolder: (path) => set((s) => ({ draftFolders: new Set(s.draftFolders).add(path), expanded: new Set(s.expanded).add(path) })),
    pruneDraftFolders: (listed) =>
      set((s) => {
        const next = new Set([...s.draftFolders].filter((p) => !listed.has(p)));
        return next.size === s.draftFolders.size ? s : { draftFolders: next };
      }),
    startRename: (path) => set({ renaming: path }),
    stopRename: () => set({ renaming: null }),
    followRequest: (from, to) =>
      set((s) => ({
        selection: s.selection?.kind === "request" && s.selection.path === from ? { kind: "request", path: to } : s.selection,
        renaming: s.renaming === from ? null : s.renaming,
      })),
  }));
}

export const apiViewStore = createApiViewStore();

export function useApiView<T>(selector: (state: ApiViewState) => T): T {
  return useStore(apiViewStore, selector);
}

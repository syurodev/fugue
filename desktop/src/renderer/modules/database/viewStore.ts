// The Database module's UI state (FUG-291): which connection the form edits, and which tree nodes are open. Module-local, so
// the sidebar (the tree) and the slot (the form) agree without props through the frame.

import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";

export type DatabaseSelection = { readonly kind: "connection"; readonly id: string } | { readonly kind: "new"; readonly nonce: number };

export interface DatabaseViewState {
  /** The workspace whose connections the tree lists next to the global ones; set by the slot, "" until then. */
  readonly workspaceId: string;
  readonly selection: DatabaseSelection | null;
  /** The keys of the open tree nodes. */
  readonly expanded: ReadonlySet<string>;
  setWorkspace(workspaceId: string): void;
  select(selection: DatabaseSelection | null): void;
  newConnection(): void;
  toggle(key: string): void;
  open(key: string): void;
  close(key: string): void;
  /** Closes every node of one connection (after a refresh or a delete). */
  closeConnection(id: string): void;
}

export type DatabaseViewStore = StoreApi<DatabaseViewState>;

export function createDatabaseViewStore(): DatabaseViewStore {
  let nonce = 0;
  return createStore<DatabaseViewState>()((set) => ({
    workspaceId: "",
    selection: null,
    expanded: new Set<string>(),
    setWorkspace: (workspaceId) => set((s) => (s.workspaceId === workspaceId ? s : { workspaceId })),
    select: (selection) => set({ selection }),
    newConnection: () => set({ selection: { kind: "new", nonce: ++nonce } }),
    toggle: (key) =>
      set((s) => {
        const expanded = new Set(s.expanded);
        if (!expanded.delete(key)) expanded.add(key);
        return { expanded };
      }),
    open: (key) => set((s) => (s.expanded.has(key) ? s : { expanded: new Set(s.expanded).add(key) })),
    close: (key) =>
      set((s) => {
        if (!s.expanded.has(key)) return s;
        const expanded = new Set(s.expanded);
        expanded.delete(key);
        return { expanded };
      }),
    closeConnection: (id) => set((s) => ({ expanded: new Set([...s.expanded].filter((k) => !k.includes(`:${id}:`) && !k.endsWith(`:${id}`))) })),
  }));
}

export const databaseViewStore = createDatabaseViewStore();

export function useDatabaseView<T>(selector: (state: DatabaseViewState) => T): T {
  return useStore(databaseViewStore, selector);
}

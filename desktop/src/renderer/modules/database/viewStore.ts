// The Database module's UI state (FUG-291): which connection the form edits, and which tree nodes are open. Module-local, so
// the sidebar (the tree) and the slot (the form) agree without props through the frame.

import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";

import { closeConnectionTabs, closeTab, noTabs, openTab, type TableTab, type TabsState } from "./workbench/tabs";

/** `tables`: the slot shows the table workbench and its open tabs. */
export type DatabaseSelection =
  | { readonly kind: "connection"; readonly id: string }
  | { readonly kind: "new"; readonly nonce: number }
  | { readonly kind: "tables" };

export interface DatabaseViewState {
  /** The workspace whose connections the tree lists next to the global ones; set by the slot, "" until then. */
  readonly workspaceId: string;
  readonly selection: DatabaseSelection | null;
  /** The keys of the open tree nodes. */
  readonly expanded: ReadonlySet<string>;
  /** The open table tabs of the workbench (FUG-292). */
  readonly workbench: TabsState;
  /** A new `.sql` file the tree made, waiting for a slot to open it (the tree has no slot of its own): FUG-293. */
  readonly sqlFileRequest: SqlFileRequest | null;
  requestSqlFile(request: Omit<SqlFileRequest, "nonce">): void;
  clearSqlFileRequest(nonce: number): void;
  setWorkspace(workspaceId: string): void;
  select(selection: DatabaseSelection | null): void;
  newConnection(): void;
  toggle(key: string): void;
  open(key: string): void;
  close(key: string): void;
  /** Closes every node of one connection (after a refresh or a delete). */
  closeConnection(id: string): void;
  /** Opens a table in the workbench: its tab, or the existing one. */
  openTable(tab: Omit<TableTab, "id">): void;
  closeTab(id: string): void;
  activateTab(id: string): void;
}

/** A `.sql` file to open: where it is and the connection it runs on. */
export interface SqlFileRequest {
  readonly nonce: number;
  readonly workspaceId: string;
  readonly rootName: string;
  readonly path: string;
  readonly connectionId: string;
}

export type DatabaseViewStore = StoreApi<DatabaseViewState>;

export function createDatabaseViewStore(): DatabaseViewStore {
  let nonce = 0;
  let jumps = 0;
  let requests = 0;
  return createStore<DatabaseViewState>()((set) => ({
    workspaceId: "",
    selection: null,
    expanded: new Set<string>(),
    workbench: noTabs,
    sqlFileRequest: null,
    requestSqlFile: (request) => set({ sqlFileRequest: { ...request, nonce: ++requests } }),
    clearSqlFileRequest: (nonce) => set((s) => (s.sqlFileRequest?.nonce === nonce ? { sqlFileRequest: null } : s)),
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
    closeConnection: (id) =>
      set((s) => ({
        expanded: new Set([...s.expanded].filter((k) => !k.includes(`:${id}:`) && !k.endsWith(`:${id}`))),
        workbench: closeConnectionTabs(s.workbench, id),
      })),
    openTable: (tab) => set((s) => ({ selection: { kind: "tables" }, workbench: openTab(s.workbench, tab, ++jumps) })),
    closeTab: (id) =>
      set((s) => {
        const workbench = closeTab(s.workbench, id);
        return { workbench, selection: workbench.tabs.length === 0 && s.selection?.kind === "tables" ? null : s.selection };
      }),
    activateTab: (id) =>
      set((s) => (s.workbench.tabs.some((t) => t.id === id) ? { workbench: { ...s.workbench, activeId: id }, selection: { kind: "tables" } } : s)),
  }));
}

export const databaseViewStore = createDatabaseViewStore();

export function useDatabaseView<T>(selector: (state: DatabaseViewState) => T): T {
  return useStore(databaseViewStore, selector);
}

// The task hub's UI state: the sidebar's selected view, the list's filter
// text, the display state (grouping, columns, collapsed groups) and the
// selected row. Module-local, so the sidebar and every list pane agree.

import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";
import {
  type ColumnId,
  DEFAULT_DISPLAY,
  type DisplayState,
  type GroupingMode,
  type WorkitemsViewId,
  withColumn,
  withGroupCollapsed,
  withGrouping,
} from "./workitemsModel";

export interface WorkitemsViewState {
  readonly viewId: WorkitemsViewId;
  readonly query: string;
  readonly display: DisplayState;
  readonly selectedItemId: string | null;
  /** Bumped every time a view or its rows change so a list pane can re-anchor its selection. */
  readonly selectionEpoch: number;
  selectView(viewId: WorkitemsViewId): void;
  setQuery(query: string): void;
  setGrouping(grouping: GroupingMode): void;
  setColumn(column: ColumnId, visible: boolean): void;
  setGroupCollapsed(groupId: string, collapsed: boolean): void;
  selectItem(itemId: string | null): void;
}

export type WorkitemsViewStore = StoreApi<WorkitemsViewState>;

export function createWorkitemsViewStore(): WorkitemsViewStore {
  return createStore<WorkitemsViewState>()((set) => ({
    viewId: "all",
    query: "",
    display: DEFAULT_DISPLAY,
    selectedItemId: null,
    selectionEpoch: 0,
    selectView: (viewId) => set((state) => (viewId === state.viewId ? state : { viewId, selectedItemId: null, selectionEpoch: state.selectionEpoch + 1 })),
    setQuery: (query) => set((state) => (query === state.query ? state : { query, selectedItemId: null, selectionEpoch: state.selectionEpoch + 1 })),
    setGrouping: (grouping) =>
      set((state) => {
        const display = withGrouping(state.display, grouping);
        return display === state.display ? state : { display, selectedItemId: null, selectionEpoch: state.selectionEpoch + 1 };
      }),
    setColumn: (column, visible) => set((state) => ({ display: withColumn(state.display, column, visible) })),
    setGroupCollapsed: (groupId, collapsed) => set((state) => ({ display: withGroupCollapsed(state.display, groupId, collapsed) })),
    selectItem: (selectedItemId) =>
      set((state) => (selectedItemId === state.selectedItemId ? state : { selectedItemId, selectionEpoch: state.selectionEpoch + 1 })),
  }));
}

export const workitemsViewStore = createWorkitemsViewStore();

export function useWorkitemsView<T>(selector: (state: WorkitemsViewState) => T): T {
  return useStore(workitemsViewStore, selector);
}

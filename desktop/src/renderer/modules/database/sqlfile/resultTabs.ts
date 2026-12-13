// The result tabs of a SQL file (FUG-293), as pure transitions. One tab per result set. A tab can be pinned: a new run replaces the tabs that
// are not pinned and leaves the pinned ones, which come first. A pinned tab keeps the rows it has but not its cursor (the host holds one
// cursor per session, the last result of the latest run), so it cannot page any more.

import type { ResultVM, RunResultVM } from "../../../data";
import { appendPage, firstPage, type GridData } from "../grid/pageStore";

export interface ResultTab {
  readonly id: string;
  /** Shown on the tab: "Result 2", or "Error". */
  readonly title: string;
  readonly pinned: boolean;
  /** The run that made it, counted from 1 per file. */
  readonly run: number;
  /** The run's query id: FetchPage and FetchCell name it. */
  readonly queryId: string;
  /** The exact statement that made this result (not the whole selection), for Export and the tooltip; "" when the host did not say where it is. */
  readonly sql: string;
  readonly result: RunResultVM;
  /** The rows the tab holds: its first page, and the pages read since. */
  readonly grid: GridData;
  /** The host still holds this result's cursor, so its next page can be read. */
  readonly pageable: boolean;
}

export interface TabsState {
  readonly tabs: readonly ResultTab[];
  readonly activeId: string | null;
}

export const NO_TABS: TabsState = { tabs: [], activeId: null };

/** The tabs a run made, named in order. A failed statement is named "Error". */
export function tabsOfRun(
  run: number,
  queryId: string,
  results: readonly RunResultVM[],
  sqlOf: (r: RunResultVM) => string,
  newId: () => string,
  pageableIndex: (r: RunResultVM, last: boolean) => boolean,
): ResultTab[] {
  return results.map((result, i) => ({
    id: newId(),
    title: result.error ? "Error" : `Result ${i + 1}`,
    pinned: false,
    run,
    queryId,
    sql: sqlOf(result),
    result,
    grid: firstPage(queryId, result),
    pageable: pageableIndex(result, i === results.length - 1),
  }));
}

/** A run replaces the tabs that are not pinned; the pinned ones stay, first, with their cursor gone. The first new tab is shown. */
export function applyRun(state: TabsState, fresh: readonly ResultTab[]): TabsState {
  const kept = state.tabs.filter((t) => t.pinned).map((t) => (t.pageable ? { ...t, pageable: false } : t));
  const tabs = [...kept, ...fresh];
  const stillActive = fresh.length === 0 && state.activeId !== null && tabs.some((t) => t.id === state.activeId);
  return { tabs, activeId: stillActive ? state.activeId : (fresh[0]?.id ?? tabs[0]?.id ?? null) };
}

/** Pinned tabs come first, in the order they were pinned in. */
export function togglePin(state: TabsState, id: string): TabsState {
  const target = state.tabs.find((t) => t.id === id);
  if (!target) return state;
  const flipped = { ...target, pinned: !target.pinned };
  const rest = state.tabs.filter((t) => t.id !== id);
  const pinned = rest.filter((t) => t.pinned);
  const loose = rest.filter((t) => !t.pinned);
  // A tab that is pinned joins the end of the pinned ones; one that is unpinned goes to the head of the others.
  return { ...state, tabs: [...pinned, flipped, ...loose] };
}

export const selectTab = (state: TabsState, id: string): TabsState => (state.tabs.some((t) => t.id === id) ? { ...state, activeId: id } : state);

/** Closing the shown tab shows its neighbour on the left, else the one on the right. */
export function closeTab(state: TabsState, id: string): TabsState {
  const at = state.tabs.findIndex((t) => t.id === id);
  if (at < 0) return state;
  const tabs = state.tabs.filter((t) => t.id !== id);
  if (state.activeId !== id) return { ...state, tabs };
  return { tabs, activeId: (tabs[at - 1] ?? tabs[at])?.id ?? null };
}

/** A page read later is appended to the rows of the tab; the page ending the result (no more rows) takes the cursor away. */
export function withPage(state: TabsState, id: string, page: ResultVM): TabsState {
  return {
    ...state,
    tabs: state.tabs.map((t) => {
      if (t.id !== id) return t;
      const grid = appendPage(t.grid, t.queryId, page);
      return { ...t, grid, pageable: grid.hasMore && t.pageable };
    }),
  };
}

/** A run that adds to the one in progress (Run All): the tabs already shown lose their cursor, since the host keeps one per session. */
export function appendRun(state: TabsState, fresh: readonly ResultTab[]): TabsState {
  const have = new Set(state.tabs.map((t) => t.id));
  const tabs = [...state.tabs.map((t) => (t.pageable ? { ...t, pageable: false } : t)), ...fresh.filter((t) => !have.has(t.id))];
  return { ...state, tabs, activeId: state.activeId ?? fresh[0]?.id ?? null };
}

/** The cursor of a tab was lost (it expired, or the session closed): it keeps its rows and pages no more. */
export function withoutCursor(state: TabsState, id: string): TabsState {
  return { ...state, tabs: state.tabs.map((t) => (t.id === id ? { ...t, pageable: false } : t)) };
}

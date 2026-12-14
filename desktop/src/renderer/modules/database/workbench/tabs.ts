// The open table tabs of the workbench (FUG-292), as pure transitions. A table opens once: choosing it again shows its tab. A foreign key
// jump always opens a tab of its own, since it shows a row of the referenced table, not the table. Each open tab holds a session on the
// host, so the number of tabs is bounded.

import type { FkJumpRequest } from "../../../data";
import type { TableTabKind } from "../objectKindIcon";

export const MAX_TABS = 8;

export interface TableTab {
  readonly id: string;
  readonly connectionId: string;
  readonly workspaceId: string;
  /** The database of the connection the table lives in: "" is the connection's own. */
  readonly database: string;
  /** The exact catalog names, which the host looks the table up by. */
  readonly schema: string;
  readonly table: string;
  /** For showing: control and bidi characters are already escaped. */
  readonly schemaDisplay: string;
  readonly tableDisplay: string;
  /** Set on a tab opened by a foreign key: the first read asks the host to build the condition from the key. */
  readonly fkJump: FkJumpRequest | null;
  /** What the tree shows the object as; the tab shows the same icon. */
  readonly kind: TableTabKind;
}

export interface TabsState {
  readonly tabs: readonly TableTab[];
  readonly activeId: string | null;
}

export const noTabs: TabsState = { tabs: [], activeId: null };

export const tabId = (t: Pick<TableTab, "connectionId" | "database" | "schema" | "table">): string =>
  `${t.connectionId}\u0000${t.database}\u0000${t.schema}\u0000${t.table}`;

/** Opens a table tab and makes it the active one. At the limit the oldest tab that is not active is closed to make room. */
export function openTab(state: TabsState, tab: Omit<TableTab, "id">, nonce: number): TabsState {
  const id = tab.fkJump ? `${tabId(tab)}\u0000jump${nonce}` : tabId(tab);
  if (state.tabs.some((t) => t.id === id)) return { ...state, activeId: id };
  let tabs = state.tabs;
  if (tabs.length >= MAX_TABS) {
    const drop = tabs.find((t) => t.id !== state.activeId);
    tabs = tabs.filter((t) => t !== drop);
  }
  return { tabs: [...tabs, { ...tab, id }], activeId: id };
}

/** Closes a tab; the one to its left (or the first) becomes active when the active one closed. */
export function closeTab(state: TabsState, id: string): TabsState {
  const at = state.tabs.findIndex((t) => t.id === id);
  if (at < 0) return state;
  const tabs = state.tabs.filter((t) => t.id !== id);
  if (state.activeId !== id) return { tabs, activeId: state.activeId };
  return { tabs, activeId: tabs[Math.max(0, at - 1)]?.id ?? null };
}

/** Closes every tab of a connection (it was deleted). */
export function closeConnectionTabs(state: TabsState, connectionId: string): TabsState {
  const tabs = state.tabs.filter((t) => t.connectionId !== connectionId);
  if (tabs.length === state.tabs.length) return state;
  return { tabs, activeId: tabs.some((t) => t.id === state.activeId) ? state.activeId : (tabs.at(-1)?.id ?? null) };
}

// Pure model of the session header's task dropdown (task-hub §8.2, C1): which
// items a session links, in what order, what the one button says, how the
// search field reads a Jira key or URL, and the keyboard selection. No React
// and no host access here.

import type { WorkItemDetailVM, WorkItemStatusCategoryVM } from "../../../data";

/** One work item as the dropdown lists it. */
export interface SessionTaskRow {
  readonly itemId: string;
  readonly key: string;
  /** Empty while the vault is locked. */
  readonly title: string;
  readonly statusCategory: WorkItemStatusCategoryVM;
  readonly state: "linked" | "suggested";
  /** The last time the link matched; orders the list. */
  readonly lastAtMs: number;
}

export interface SessionTasks {
  readonly linked: readonly SessionTaskRow[];
  readonly suggested: readonly SessionTaskRow[];
}

const byRecency = (a: SessionTaskRow, b: SessionTaskRow): number => b.lastAtMs - a.lastAtMs || a.key.localeCompare(b.key);

/**
 * The items whose session link points at this session. A dismissed link is
 * gone from both lists; an item with several links to the session counts once,
 * by its most recent live link.
 */
export function sessionTasksOf(details: Iterable<WorkItemDetailVM>, sessionId: string): SessionTasks {
  const linked: SessionTaskRow[] = [];
  const suggested: SessionTaskRow[] = [];
  for (const detail of details) {
    if (detail.archivedAtMs !== null) continue;
    let best: SessionTaskRow | null = null;
    for (const link of detail.links) {
      if (link.targetKind !== "session" || link.targetRef !== sessionId || link.state === "dismissed") continue;
      const row: SessionTaskRow = {
        itemId: detail.itemId,
        key: detail.key,
        title: detail.title,
        statusCategory: detail.snapshot?.statusCategory ?? detail.statusCategory,
        state: link.state,
        lastAtMs: link.lastAtMs,
      };
      // A linked link outranks a suggested one however old it is.
      if (best === null || (row.state === "linked" && best.state === "suggested") || (row.state === best.state && row.lastAtMs > best.lastAtMs)) best = row;
    }
    if (best) (best.state === "linked" ? linked : suggested).push(best);
  }
  return { linked: linked.sort(byRecency), suggested: suggested.sort(byRecency) };
}

/** The single button's text: the most recent item and how many more, or "Link task". */
export function taskButtonLabel(linked: readonly SessionTaskRow[]): { readonly key: string; readonly more: number } | null {
  const first = linked[0];
  return first ? { key: first.key, more: linked.length - 1 } : null;
}

/** A Jira key (`PROJ-123`) or a Jira browse URL, as the search field reads it. */
export type TaskReference = { readonly kind: "key"; readonly key: string } | { readonly kind: "url"; readonly url: string; readonly key: string };

const KEY_PATTERN = /^[A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6}$/;

/** Reads `PROJ-123` (any case) or `https://<site>/browse/PROJ-123`; anything else is a plain search. */
export function parseTaskReference(input: string): TaskReference | null {
  const text = input.trim();
  if (text === "") return null;
  if (/^https:\/\//i.test(text)) {
    let url: URL;
    try {
      url = new URL(text);
    } catch {
      return null;
    }
    if (url.protocol !== "https:" || url.username !== "" || url.password !== "") return null;
    const match = /^\/browse\/([A-Za-z][A-Za-z0-9_]{1,9}-[1-9][0-9]{0,6})\/?$/.exec(url.pathname);
    return match?.[1] ? { kind: "url", url: text, key: match[1].toUpperCase() } : null;
  }
  const key = text.toUpperCase();
  return KEY_PATTERN.test(key) ? { kind: "key", key } : null;
}

/** A case-insensitive substring match over key and title. */
export function filterTaskRows(rows: readonly SessionTaskRow[], query: string): readonly SessionTaskRow[] {
  const needle = query.trim().toLowerCase();
  if (needle === "") return rows;
  return rows.filter((row) => row.key.toLowerCase().includes(needle) || row.title.toLowerCase().includes(needle));
}

/** What the arrow keys walk through, top to bottom. */
export type TaskEntry =
  | { readonly kind: "item"; readonly id: string; readonly row: SessionTaskRow }
  | { readonly kind: "link-reference"; readonly id: "link-reference"; readonly reference: TaskReference }
  | { readonly kind: "create-local"; readonly id: "create-local"; readonly title: string };

export interface TaskSections {
  readonly linked: readonly TaskEntry[];
  readonly suggested: readonly TaskEntry[];
  /** The actions the search text offers: link by key or URL, or create a local item. */
  readonly actions: readonly TaskEntry[];
}

/**
 * The dropdown's entries for a query. A key or URL that no listed item already
 * has offers "Link"; other text with no match offers a local item.
 */
export function taskSections(tasks: SessionTasks, query: string, canCreateLocal: boolean): TaskSections {
  const asEntry = (row: SessionTaskRow): TaskEntry => ({ kind: "item", id: `${row.state}:${row.itemId}`, row });
  const linked = filterTaskRows(tasks.linked, query).map(asEntry);
  const suggested = filterTaskRows(tasks.suggested, query).map(asEntry);
  const reference = parseTaskReference(query);
  const actions: TaskEntry[] = [];
  if (reference) {
    const listed = [...tasks.linked, ...tasks.suggested].some((row) => row.key === reference.key && row.state === "linked");
    if (!listed) actions.push({ kind: "link-reference", id: "link-reference", reference });
  } else if (query.trim() !== "" && canCreateLocal && linked.length === 0 && suggested.length === 0) {
    actions.push({ kind: "create-local", id: "create-local", title: query.trim() });
  }
  return { linked, suggested, actions };
}

export function flattenSections(sections: TaskSections): readonly TaskEntry[] {
  return [...sections.linked, ...sections.suggested, ...sections.actions];
}

/** ↑↓ over the entries; no selection yet starts at the first (down) or last (up) and the ends clamp. */
export function moveEntry(entries: readonly TaskEntry[], selectedId: string | null, delta: 1 | -1): string | null {
  if (entries.length === 0) return null;
  const index = entries.findIndex((entry) => entry.id === selectedId);
  if (index < 0) return (delta > 0 ? entries[0] : entries[entries.length - 1])?.id ?? null;
  const next = Math.min(entries.length - 1, Math.max(0, index + delta));
  return entries[next]?.id ?? null;
}

/** Where the selection lands once an entry leaves the list: the next one, else the one before, else nothing. */
export function selectionAfterRemoval(entries: readonly TaskEntry[], removedId: string): string | null {
  const index = entries.findIndex((entry) => entry.id === removedId);
  if (index < 0) return null;
  return (entries[index + 1] ?? entries[index - 1])?.id ?? null;
}

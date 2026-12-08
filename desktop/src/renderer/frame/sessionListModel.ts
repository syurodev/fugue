// What a workspace's session list shows (FUG-216): open sessions always, closed ones folded under one
// disclosure that pages in, and the status line of a row. Pure; the sidebar only renders it.

import { formatAge } from "../data/formatTimestamp";
import type { SessionItem, SessionStatus } from "./types";

/** How many closed sessions one step of the fold shows. */
export const CLOSED_PAGE_SIZE = 10;

/** The most session ids kept as "opened once"; the oldest are dropped first. */
const MAX_SEEN = 200;

/** The most collapsed groups kept; the oldest are dropped first. */
const MAX_COLLAPSED = 200;

/** What the sidebar remembers between runs; saved with the window layout. */
export interface SidebarPrefs {
  /** Workspaces whose Closed fold is open. */
  readonly foldOpen: readonly string[];
  /** Sessions closed by a real error that were opened once, so they may fold away. */
  readonly seen: readonly string[];
  /** Branch and lead groups the user collapsed (FUG-230); a group is open unless its id is here. */
  readonly collapsed: readonly string[];
}

export const EMPTY_SIDEBAR_PREFS: SidebarPrefs = { foldOpen: [], seen: [], collapsed: [] };

export function toggleCollapsed(prefs: SidebarPrefs, groupId: string): SidebarPrefs {
  const has = prefs.collapsed.includes(groupId);
  return { ...prefs, collapsed: has ? prefs.collapsed.filter((id) => id !== groupId) : [...prefs.collapsed, groupId].slice(-MAX_COLLAPSED) };
}

export function toggleFold(prefs: SidebarPrefs, workspaceId: string): SidebarPrefs {
  const open = prefs.foldOpen.includes(workspaceId);
  return { ...prefs, foldOpen: open ? prefs.foldOpen.filter((id) => id !== workspaceId) : [...prefs.foldOpen, workspaceId] };
}

/** Records sessions as opened; returns the same object when nothing is new. */
export function markSeen(prefs: SidebarPrefs, ids: readonly string[]): SidebarPrefs {
  const fresh = ids.filter((id, i) => !prefs.seen.includes(id) && ids.indexOf(id) === i);
  if (fresh.length === 0) return prefs;
  return { ...prefs, seen: [...prefs.seen, ...fresh].slice(-MAX_SEEN) };
}

export const STATUS_LABEL: Readonly<Record<SessionStatus, string>> = {
  ready: "ready",
  running: "running",
  needs_approval: "needs you",
  waiting: "waiting",
  failed: "failed",
};

/** How long ago the session was last active, in one unit (`5m`, `2h`); empty when its time is unusable. */
export const ageOf = (session: SessionItem, nowMs: number): string => {
  const ms = Date.parse(session.updatedAt);
  return Number.isNaN(ms) ? "" : formatAge(nowMs - ms);
};

/**
 * The second line of a row: the state, plus how long ago it was last active for an idle or closed session.
 * A closed session reads `closed · 3d`, never `ready · closed`.
 */
export function sessionStatusLine(session: SessionItem, nowMs: number): string {
  const join = (head: string, tail: string | undefined) => (tail ? `${head} · ${tail}` : head);
  if (session.closed) return join("closed", ageOf(session, nowMs));
  const label = STATUS_LABEL[session.status];
  if (session.statusDetail) return join(label, session.statusDetail);
  return session.status === "ready" ? join(label, ageOf(session, nowMs)) : label;
}

export interface SessionListInput {
  /** The workspace's sessions, newest first. */
  readonly sessions: readonly SessionItem[];
  /** A filter query is typed: the fold is ignored and every session is listed. */
  readonly filtering: boolean;
  /** Sessions that must stay visible: the selected one and the ones in a slot. */
  readonly pinnedIds: ReadonlySet<string>;
  readonly seenIds: ReadonlySet<string>;
  readonly expanded: boolean;
  /** How many pages of closed sessions are shown; at least 1. */
  readonly pages: number;
}

export interface SessionList {
  /** Rows above the fold, in the order given. */
  readonly open: readonly SessionItem[];
  /** The folded sessions that are shown: none while the fold is collapsed. */
  readonly closed: readonly SessionItem[];
  /** All folded sessions, shown or not (the `N` of `Closed · N`). */
  readonly closedCount: number;
  /** Folded sessions still hidden behind `Show more`. */
  readonly remaining: number;
  /** Whether the `Closed · N` row exists. */
  readonly hasFold: boolean;
}

export function buildSessionList(input: SessionListInput): SessionList {
  if (input.filtering) return { open: input.sessions, closed: [], closedCount: 0, remaining: 0, hasFold: false };
  const open: SessionItem[] = [];
  const folded: SessionItem[] = [];
  // A closed lead stays in the tree while one of its members is open, so the member keeps its place under it.
  const leadsInUse = new Set(input.sessions.filter((s) => !s.closed && s.leadSessionId && s.leadSessionId !== s.id).map((s) => s.leadSessionId));
  for (const s of input.sessions) {
    const needsLook = s.closedByError === true && !input.seenIds.has(s.id);
    (!s.closed || needsLook || input.pinnedIds.has(s.id) || leadsInUse.has(s.id) ? open : folded).push(s);
  }
  const shown = input.expanded ? folded.slice(0, Math.max(1, input.pages) * CLOSED_PAGE_SIZE) : [];
  return { open, closed: shown, closedCount: folded.length, remaining: input.expanded ? folded.length - shown.length : 0, hasFold: folded.length > 0 };
}

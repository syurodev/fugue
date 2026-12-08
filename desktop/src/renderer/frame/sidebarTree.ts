// The sidebar's session tree (FUG-230): workspace › branch › lead session › member sessions. Pure: it turns a
// workspace's sessions into nodes, flattens the visible ones for the keyboard and names every row for a screen
// reader. The sidebar only renders what it returns.

import { ageOf, STATUS_LABEL } from "./sessionListModel";
import type { SessionItem, SessionStatus } from "./types";

export type TreeKind = "branch" | "lead" | "member" | "session";

/** What a row says about the session's state: a closed session is not "ready". */
export type RowState = SessionStatus | "closed";

export interface TreeNode {
  /** Unique in the workspace and stable across updates; the group id for a branch or a lead. */
  readonly key: string;
  readonly kind: TreeKind;
  /** Depth in the tree, from 1. */
  readonly level: number;
  /** The session a lead, member or lone row stands for; absent on a branch row. */
  readonly session?: SessionItem;
  /** A branch row: the branch name and, for a linked worktree, its folder name. */
  readonly branch?: string;
  readonly worktreeFolder?: string;
  readonly children: readonly TreeNode[];
  /** A lead row: how many members it has and the state of the team as a whole. */
  readonly memberCount?: number;
  readonly combined?: RowState;
  /** A branch row: how many sessions it holds, members included. */
  readonly sessionCount?: number;
}

const PRIORITY: readonly SessionStatus[] = ["needs_approval", "failed", "running", "waiting", "ready"];

/** The state a row shows: a close by error reads as failed; a quiet close reads as closed. */
export function rowState(session: SessionItem): RowState {
  if (session.closed) return session.closedByError ? "failed" : "closed";
  return session.status;
}

/**
 * The one state that stands for a group: whatever needs the user first, then a failure, then work in progress,
 * then waiting, then ready. Closed sessions do not count; a group of only closed sessions is closed.
 */
export function combineStates(states: readonly RowState[]): RowState {
  for (const state of PRIORITY) if (states.includes(state)) return state;
  return "closed";
}

export function stateLabel(state: RowState): string {
  return state === "closed" ? "closed" : STATUS_LABEL[state];
}

/** The last folder name of a path, whatever the separator; empty for an empty path. */
export function folderName(path: string): string {
  const parts = path.split(/[\\/]+/).filter(Boolean);
  return parts[parts.length - 1] ?? "";
}

const byRoleThenId = (a: SessionItem, b: SessionItem): number => (a.roleName ?? "").localeCompare(b.roleName ?? "") || a.id.localeCompare(b.id);

interface Placed {
  readonly branch: string;
  readonly worktree: string;
  readonly nodes: TreeNode[];
}

const branchKey = (branch: string, worktree: string): string => `b:${branch}${worktree ? `@${worktree}` : ""}`;

/**
 * Groups a workspace's sessions. `sessions` come newest activity first; the order is kept for branches (by their
 * newest session) and for the lead and lone rows inside a branch. Members sit under their lead, ordered by role
 * name then id, so a row does not jump each time a member works. A member whose lead is not in the list (gone,
 * or in another workspace) is a lone session under its own branch. Sessions with no known branch have no branch
 * row: they come last, as the flat list showed them before.
 */
export function buildSidebarTree(sessions: readonly SessionItem[]): readonly TreeNode[] {
  const byId = new Map(sessions.map((s) => [s.id, s]));
  const isLead = (s: SessionItem): boolean => !s.leadSessionId || s.leadSessionId === s.id;
  const leadOf = (s: SessionItem): SessionItem | undefined => {
    if (!s.leadSessionId || s.leadSessionId === s.id) return undefined;
    const lead = byId.get(s.leadSessionId);
    return lead && isLead(lead) ? lead : undefined;
  };
  const members = new Map<string, SessionItem[]>();
  for (const s of sessions) {
    const lead = leadOf(s);
    if (lead) members.set(lead.id, [...(members.get(lead.id) ?? []), s]);
  }

  const groups = new Map<string, Placed>();
  const ungrouped: TreeNode[] = [];
  for (const s of sessions) {
    if (leadOf(s)) continue;
    const own = members.get(s.id)?.slice().sort(byRoleThenId);
    const branch = s.branch ?? "";
    const worktree = s.worktree ?? "";
    const base = branch ? 2 : 1;
    const node: TreeNode = own?.length ? leadNode(s, own, base) : { key: `s:${s.id}`, kind: "session", level: base, session: s, children: [] };
    if (!branch) {
      ungrouped.push(node);
      continue;
    }
    const key = branchKey(branch, worktree);
    const group = groups.get(key) ?? { branch, worktree, nodes: [] };
    group.nodes.push(node);
    groups.set(key, group);
  }

  const out: TreeNode[] = [];
  for (const [key, group] of groups) {
    out.push({
      key,
      kind: "branch",
      level: 1,
      branch: group.branch,
      ...(group.worktree ? { worktreeFolder: folderName(group.worktree) } : {}),
      sessionCount: group.nodes.reduce((sum, n) => sum + 1 + n.children.length, 0),
      children: group.nodes,
    });
  }
  return [...out, ...ungrouped];
}

function leadNode(lead: SessionItem, own: readonly SessionItem[], level: number): TreeNode {
  return {
    key: `l:${lead.id}`,
    kind: "lead",
    level,
    session: lead,
    memberCount: own.length,
    combined: combineStates([lead, ...own].map(rowState)),
    children: own.map((m) => ({ key: `s:${m.id}`, kind: "member", level: level + 1, session: m, children: [] })),
  };
}

/** One visible row, in screen order, for the keyboard. */
export interface VisibleRow {
  readonly node: TreeNode;
  readonly parentKey: string | null;
  readonly expandable: boolean;
  readonly expanded: boolean;
  /** 1-based place among its siblings and how many siblings there are (`aria-posinset`, `aria-setsize`). */
  readonly posInSet: number;
  readonly setSize: number;
}

/** The rows that are on screen: a collapsed group hides its children. `forceOpen` (a filter is typed) opens every group. */
export function visibleRows(nodes: readonly TreeNode[], collapsed: ReadonlySet<string>, forceOpen: boolean): readonly VisibleRow[] {
  const out: VisibleRow[] = [];
  const walk = (list: readonly TreeNode[], parentKey: string | null) => {
    list.forEach((node, i) => {
      const expandable = node.children.length > 0;
      const expanded = expandable && (forceOpen || !collapsed.has(node.key));
      out.push({ node, parentKey, expandable, expanded, posInSet: i + 1, setSize: list.length });
      if (expanded) walk(node.children, node.key);
    });
  };
  walk(nodes, null);
  return out;
}

export type TreeKey = "ArrowDown" | "ArrowUp" | "ArrowLeft" | "ArrowRight" | "Home" | "End";

export interface TreeMove {
  /** The row to focus, when focus moves. */
  readonly focus?: string;
  /** A group to open or close. */
  readonly toggle?: { readonly key: string; readonly open: boolean };
}

/**
 * What a navigation key does (the ARIA tree pattern): Down and Up step through the visible rows, Home and End
 * jump to the first and last, Right opens a closed group or enters an open one, Left closes an open group or
 * climbs to its parent. A key that does nothing returns an empty move.
 */
export function treeMove(rows: readonly VisibleRow[], current: string, key: TreeKey): TreeMove {
  const index = rows.findIndex((r) => r.node.key === current);
  const row = rows[index];
  const to = (i: number): TreeMove => {
    const target = rows[i];
    return target ? { focus: target.node.key } : {};
  };
  if (!row) return to(0);
  switch (key) {
    case "ArrowDown":
      return to(index + 1);
    case "ArrowUp":
      return to(index - 1);
    case "Home":
      return to(0);
    case "End":
      return to(rows.length - 1);
    case "ArrowRight":
      if (!row.expandable) return {};
      return row.expanded ? to(index + 1) : { toggle: { key: row.node.key, open: true } };
    case "ArrowLeft":
      if (row.expanded) return { toggle: { key: row.node.key, open: false } };
      return row.parentKey ? { focus: row.parentKey } : {};
  }
}

const plural = (n: number, one: string): string => `${n} ${one}${n === 1 ? "" : "s"}`;

/** The accessible name of a row: what it is, its role and its state, so a screen reader needs no colour or layout. */
export function rowLabel(node: TreeNode, nowMs: number): string {
  if (node.kind === "branch") {
    const where = node.worktreeFolder ? `, worktree ${node.worktreeFolder}` : "";
    return `Branch ${node.branch}${where}, ${plural(node.sessionCount ?? 0, "session")}`;
  }
  const s = node.session as SessionItem;
  const age = ageOf(s, nowMs);
  const state = stateLabel(rowState(s));
  const detail = s.statusDetail && !s.closed ? ` ${s.statusDetail}` : "";
  const when = !age ? "" : age === "now" ? ", just now" : `, ${age} ago`;
  const model = [s.vendor, s.model].filter(Boolean).join(" ");
  if (node.kind === "lead") {
    return `${s.title}, team lead${s.roleName ? ` ${s.roleName}` : ""}, ${plural(node.memberCount ?? 0, "member")}, team ${stateLabel(node.combined ?? "closed")}, ${model}, ${state}${detail}${when}`;
  }
  if (node.kind === "member") {
    return `${s.roleName || s.title}, team member, ${model}, ${state}${detail}${when}`;
  }
  return `${s.title}, ${model}, ${state}${detail}${when}`;
}

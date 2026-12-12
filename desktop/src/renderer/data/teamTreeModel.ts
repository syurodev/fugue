// The pure rules of the team tree, the member rows and the revision check that
// keeps an unchanged card from being drawn again (desktop-app §5.2, DA-E07).

import { STATE_ASKING, STATE_FAILED, type ThreadTone, threadRootOf } from "./teamChannelModel";
import type { ChannelLineVM, TaskNodeVM, TeamViewVM } from "./teamTypes";

export interface BadgeStyle {
  readonly label: string;
  readonly tone: ThreadTone | "violet";
  /** queued and stopped cards are drawn dim. */
  readonly dim: boolean;
}

export function stateBadge(state: string): BadgeStyle {
  switch (state) {
    case "starting":
    case "running":
    case "checking":
    case "integrating":
      return { label: state, tone: "info", dim: false };
    case "done":
      return { label: "done", tone: "success", dim: false };
    case STATE_ASKING:
    case "needs_you":
    case "review":
      return { label: "needs you", tone: "warning", dim: false };
    case STATE_FAILED:
      return { label: "failed", tone: "danger", dim: false };
    case "unknown":
      return { label: "unknown", tone: "violet", dim: false };
    case "stopped":
    case "queued":
      return { label: state, tone: "neutral", dim: true };
    default:
      return { label: state === "" ? "unknown" : state.replaceAll("_", " "), tone: "neutral", dim: false };
  }
}

export interface TreeNode {
  readonly node: TaskNodeVM;
  readonly children: readonly TreeNode[];
}

/** The task a card is placed under: the attempt a retry replaces, or the done task a follow-up continues. */
const originOf = (n: TaskNodeVM): string => n.retryOf || n.followUpOf;

/** A retry or a follow-up sits directly under the task it comes from; the rest keep the host's order. */
function orderRetries(siblings: readonly TaskNodeVM[]): readonly TaskNodeVM[] {
  const out = siblings.filter((n) => originOf(n) === "" || !siblings.some((o) => o.taskId === originOf(n)));
  const retries = siblings.filter((n) => !out.includes(n));
  let pending = retries;
  while (pending.length > 0) {
    const placed = pending.filter((r) => out.some((o) => o.taskId === originOf(r)));
    if (placed.length === 0) break;
    for (const r of placed) {
      const at = out.findIndex((o) => o.taskId === originOf(r));
      out.splice(at + 1, 0, r);
    }
    pending = pending.filter((r) => !placed.includes(r));
  }
  return [...out, ...pending];
}

/** The agent tree: the lead at the root, children under their parent. A cycle or a missing parent makes a node a root. */
export function buildTree(tasks: readonly TaskNodeVM[]): readonly TreeNode[] {
  const ids = new Set(tasks.map((t) => t.taskId));
  const kids = new Map<string, TaskNodeVM[]>();
  for (const t of tasks) {
    const parent = t.parentTaskId !== "" && ids.has(t.parentTaskId) && t.parentTaskId !== t.taskId ? t.parentTaskId : "";
    kids.set(parent, [...(kids.get(parent) ?? []), t]);
  }
  const seen = new Set<string>();
  const grow = (n: TaskNodeVM): TreeNode => {
    seen.add(n.taskId);
    const children = orderRetries(kids.get(n.taskId) ?? [])
      .filter((c) => !seen.has(c.taskId))
      .map(grow);
    return { node: n, children };
  };
  const roots = orderRetries(kids.get("") ?? []).map(grow);
  for (const t of tasks) if (!seen.has(t.taskId)) roots.push(grow(t));
  return roots;
}

export interface TreeRow {
  readonly node: TaskNodeVM;
  readonly depth: number;
  readonly childCount: number;
  readonly collapsed: boolean;
}

/** The rows a tree shows: a collapsed node hides its subtree. */
export function flattenTree(roots: readonly TreeNode[], collapsed: ReadonlySet<string>): readonly TreeRow[] {
  const rows: TreeRow[] = [];
  const walk = (n: TreeNode, depth: number): void => {
    const isCollapsed = collapsed.has(n.node.taskId) && n.children.length > 0;
    rows.push({ node: n.node, depth, childCount: n.children.length, collapsed: isCollapsed });
    if (!isCollapsed) for (const c of n.children) walk(c, depth + 1);
  };
  for (const r of roots) walk(r, 0);
  return rows;
}

/** The ids on the path from the root to `id`, `id` excluded; they must be open for `id` to show. */
export function ancestorsOf(tasks: readonly TaskNodeVM[], id: string): readonly string[] {
  const byId = new Map(tasks.map((t) => [t.taskId, t]));
  const path: string[] = [];
  const seen = new Set<string>([id]);
  for (let p = byId.get(id)?.parentTaskId ?? ""; p !== "" && byId.has(p) && !seen.has(p); p = byId.get(p)?.parentTaskId ?? "") {
    seen.add(p);
    path.push(p);
  }
  return path;
}

export interface TreeSummary {
  /** Every task but the lead. */
  readonly agentCount: number;
  readonly runningCount: number;
  readonly needsYou: readonly TaskNodeVM[];
  readonly failed: readonly TaskNodeVM[];
}

export function summarizeTree(tasks: readonly TaskNodeVM[]): TreeSummary {
  const agents = tasks.filter((t) => t.hierarchyRole !== "lead");
  return {
    agentCount: agents.length,
    runningCount: agents.filter((t) => stateBadge(t.state).tone === "info").length,
    needsYou: tasks.filter((t) => stateBadge(t.state).tone === "warning"),
    failed: tasks.filter((t) => t.state === STATE_FAILED),
  };
}

/** Everything a card draws; a card is drawn again only when this changes. */
export function revisionKey(n: TaskNodeVM): string {
  return [
    n.taskId,
    n.state,
    n.failureCode,
    n.goal,
    n.vendor,
    n.model,
    n.catalogRole,
    n.hierarchyRole,
    n.attempt,
    n.lastChannelSeq,
    n.elapsedMs,
    n.sessionId,
    n.parentTaskId,
    n.followUpOf,
    n.followUpMode,
    n.followUpReason,
    n.usage?.inputTokens,
    n.usage?.outputTokens,
    n.usage?.cachedTokens,
    n.usage?.costMinor,
    n.usage?.currency,
  ].join("\u0000");
}

/**
 * The next view with every unchanged task kept as the same object, so a
 * memoised card sees an equal prop and is not drawn again when a sibling
 * changes.
 */
export function reuseView(prev: TeamViewVM | undefined, next: TeamViewVM): TeamViewVM {
  if (!prev) return next;
  const held = new Map(prev.tasks.map((t) => [t.taskId, t]));
  const tasks = next.tasks.map((t) => {
    const old = held.get(t.taskId);
    return old && revisionKey(old) === revisionKey(t) ? old : t;
  });
  const same = tasks.length === prev.tasks.length && tasks.every((t, i) => t === prev.tasks[i]);
  return { ...next, tasks: same ? prev.tasks : tasks };
}

export function formatElapsed(ms: number): string {
  if (ms <= 0) return "—";
  const total = Math.max(1, Math.round(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) return `${h}h${String(m).padStart(2, "0")}m`;
  if (m > 0) return `${m}m${String(s).padStart(2, "0")}s`;
  return `${s}s`;
}

export interface MemberRow {
  readonly node: TaskNodeVM;
  /** The agent's newest line in the channel, when the lines held include it. */
  readonly latest: ChannelLineVM | undefined;
  /** The `#n` of the last line addressed to the agent; 0 when none. */
  readonly receivedSeq: number;
}

export function memberRows(tasks: readonly TaskNodeVM[], lines: readonly ChannelLineVM[]): readonly MemberRow[] {
  const bySeq = new Map(lines.map((l) => [l.channelSeq, l]));
  const received = new Map<string, number>();
  for (const l of lines) if (l.recipientTaskId !== "") received.set(l.recipientTaskId, Math.max(received.get(l.recipientTaskId) ?? 0, l.channelSeq));
  return tasks.map((node) => {
    let latest = bySeq.get(node.lastChannelSeq);
    if (!latest) {
      const root = threadRootOf(node.taskId);
      for (const l of lines) if ((l.senderTaskId === node.taskId || l.threadRoot === root) && (!latest || l.channelSeq > latest.channelSeq)) latest = l;
    }
    return { node, latest, receivedSeq: received.get(node.taskId) ?? 0 };
  });
}

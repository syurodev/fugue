// The pure rules behind the Trace and Tokens & cost tabs of the team board
// (DA-E13): rows in tree order, the time window of the trace, and the number
// formats. Everything here is metadata the host aggregated; nothing is guessed.

import { buildTree, type TreeNode } from "./teamTreeModel";
import type { TaskNodeVM, ToolSpanVM, UsageVM } from "./teamTypes";

/** 39500 -> "39.5K", 1200000 -> "1.2M"; counts under a thousand stay whole. */
export function formatTokens(n: number): string {
  if (n < 1000) return String(n);
  if (n < 1_000_000) return `${trimZero((n / 1000).toFixed(1))}K`;
  return `${trimZero((n / 1_000_000).toFixed(1))}M`;
}

const trimZero = (s: string): string => (s.endsWith(".0") ? s.slice(0, -2) : s);

/** Integer minor units drawn in the account's currency; a subscription account reports no price and shows a dash. */
export function formatCost(costMinor: number, currency: string): string {
  if (currency === "") return "—";
  const digits = new Intl.NumberFormat("en-US", { style: "currency", currency }).resolvedOptions().maximumFractionDigits ?? 2;
  return new Intl.NumberFormat("en-US", { style: "currency", currency }).format(costMinor / 10 ** digits);
}

export interface OrderedRow {
  readonly node: TaskNodeVM;
  readonly depth: number;
}

/** Every task in tree order with its depth; the order the canvas and both tabs share. */
export function treeRows(tasks: readonly TaskNodeVM[]): readonly OrderedRow[] {
  const rows: OrderedRow[] = [];
  const walk = (n: TreeNode, depth: number) => {
    rows.push({ node: n.node, depth });
    for (const c of n.children) walk(c, depth + 1);
  };
  for (const root of buildTree(tasks)) walk(root, 0);
  return rows;
}

export interface UsageRow extends OrderedRow {
  /** The task's own cost as a share of the team's largest single cost, 0 to 1. */
  readonly share: number;
  /** The task's cost plus its subtree's, in the task's currency; null when it has none to add. */
  readonly branchMinor: number | null;
}

/** Rows of the Tokens & cost table with the per-branch total the table shows beside each parent. */
export function usageRows(tasks: readonly TaskNodeVM[]): readonly UsageRow[] {
  const rows = treeRows(tasks);
  const own = (n: TaskNodeVM) => (n.usage && n.usage.currency !== "" ? n.usage.costMinor : 0);
  const peak = Math.max(0, ...rows.map((r) => own(r.node)));
  return rows.map((row, i) => {
    let branch = own(row.node);
    let children = false;
    for (let j = i + 1; j < rows.length && (rows[j]?.depth ?? 0) > row.depth; j += 1) {
      const next = rows[j];
      if (!next) break;
      if (next.depth === row.depth + 1) children = true;
      branch += own(next.node);
    }
    return { ...row, share: peak === 0 ? 0 : own(row.node) / peak, branchMinor: children && branch > 0 && row.node.usage?.currency ? branch : null };
  });
}

export interface TraceSpan {
  readonly span: ToolSpanVM;
  /** 0 to 1 across the trace window. */
  readonly left: number;
  readonly width: number;
}

export interface TraceRow extends OrderedRow {
  readonly left: number;
  readonly width: number;
  readonly running: boolean;
  /** Calls the host did not list for this task. */
  readonly unlisted: number;
  readonly spans: readonly TraceSpan[];
}

export interface TraceModel {
  readonly rows: readonly TraceRow[];
  readonly startMs: number;
  readonly endMs: number;
  /** Offsets from the start, in milliseconds, for the axis. */
  readonly ticks: readonly number[];
}

const STEPS_S = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800, 3600];

function axisTicks(durationMs: number): readonly number[] {
  const step = (STEPS_S.find((s) => s * 1000 * 8 >= durationMs) ?? 3600) * 1000;
  const ticks: number[] = [];
  for (let t = 0; t <= durationMs; t += step) ticks.push(t);
  return ticks;
}

/** The trace window runs from the first start to the last end, or to `nowMs` while something still runs. A task that never started has no bar. */
export function traceModel(tasks: readonly TaskNodeVM[], nowMs: number): TraceModel {
  const started = tasks.filter((t) => t.startedAtMs > 0);
  if (started.length === 0)
    return { rows: treeRows(tasks).map((r) => ({ ...r, left: 0, width: 0, running: false, unlisted: 0, spans: [] })), startMs: 0, endMs: 0, ticks: [] };
  const startMs = Math.min(...started.map((t) => t.startedAtMs));
  const endOf = (t: TaskNodeVM) => (t.endedAtMs > 0 ? t.endedAtMs : Math.max(nowMs, t.startedAtMs));
  const endMs = Math.max(...started.map(endOf), startMs + 1000);
  const total = endMs - startMs;
  const frac = (ms: number) => Math.min(1, Math.max(0, (ms - startMs) / total));
  const rows = treeRows(tasks).map<TraceRow>((row) => {
    const t = row.node;
    if (t.startedAtMs <= 0) return { ...row, left: 0, width: 0, running: false, unlisted: 0, spans: [] };
    const end = endOf(t);
    const spans = t.toolSpans.map<TraceSpan>((span) => {
      const to = span.durationMs > 0 ? span.startedAtMs + span.durationMs : end;
      return { span, left: frac(span.startedAtMs), width: Math.max(frac(to) - frac(span.startedAtMs), 0.004) };
    });
    return {
      ...row,
      left: frac(t.startedAtMs),
      width: Math.max(frac(end) - frac(t.startedAtMs), 0.004),
      running: t.endedAtMs <= 0,
      unlisted: Math.max(0, t.toolCallCount - t.toolSpans.length),
      spans,
    };
  });
  return { rows, startMs, endMs, ticks: axisTicks(total) };
}

/** "0s", "45s", "1m15s": an axis offset. */
export function formatOffset(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  return s % 60 === 0 ? `${m}m` : `${m}m${String(s % 60).padStart(2, "0")}s`;
}

/** Sum of the tokens a team spent, for the dock's summary strip. */
export function totalTokens(usage: UsageVM | null): number {
  return usage ? usage.inputTokens + usage.outputTokens : 0;
}

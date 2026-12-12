// The pure rules behind the usage readout of the Tree tab (FUG-29): what each
// agent and the whole team have used against the team budget and the account
// quota, and when a figure is near its limit. Quota comes from the accounts
// topic, never from the team read model, so it is read here and not copied.

import type { AccountVM } from "./accountsModel";
import { formatCost, formatTokens, totalTokens } from "./teamMetrics";
import type { TaskNodeVM, TeamViewVM, UsageVM } from "./teamTypes";

export type UsageLevel = "ok" | "near" | "over";

/** A figure is "near" its limit from this fraction of it. */
export const NEAR_FRACTION = 0.8;

/** `used` against `limit`: a limit of zero or less means none is set, so nothing is near it. */
export function limitLevel(used: number, limit: number): UsageLevel {
  if (!(limit > 0) || !Number.isFinite(used)) return "ok";
  if (used >= limit) return "over";
  return used >= limit * NEAR_FRACTION ? "near" : "ok";
}

export interface BudgetMeter {
  readonly kind: "agents" | "time";
  readonly used: number;
  readonly limit: number;
  readonly level: UsageLevel;
}

const ACTIVE = "active";

/** Time the team has run: from the first start to now while it is active, to the last end once it is not. 0 before anything started. */
export function teamElapsedMs(tasks: readonly TaskNodeVM[], teamState: string, nowMs: number): number {
  let first = 0;
  let last = 0;
  for (const t of tasks) {
    if (t.startedAtMs <= 0) continue;
    first = first === 0 ? t.startedAtMs : Math.min(first, t.startedAtMs);
    last = Math.max(last, t.endedAtMs > 0 ? t.endedAtMs : t.startedAtMs + t.elapsedMs);
  }
  if (first === 0) return 0;
  return Math.max(0, (teamState === ACTIVE ? Math.max(nowMs, last) : last) - first);
}

/** The team budget against what the team has used: agents (every task but the lead, retries included, as the host counts them) and time. Empty when the team has no budget. */
export function budgetMeters(view: Pick<TeamViewVM, "budget" | "tasks" | "summary">, nowMs: number): readonly BudgetMeter[] {
  const budget = view.budget;
  if (!budget) return [];
  const out: BudgetMeter[] = [];
  if (budget.maxAgents > 0) {
    const used = view.tasks.filter((t) => t.hierarchyRole !== "lead").length;
    out.push({ kind: "agents", used, limit: budget.maxAgents, level: limitLevel(used, budget.maxAgents) });
  }
  if (budget.maxDurationSeconds > 0) {
    const usedS = Math.floor(teamElapsedMs(view.tasks, view.summary.state, nowMs) / 1000);
    out.push({ kind: "time", used: usedS, limit: budget.maxDurationSeconds, level: limitLevel(usedS, budget.maxDurationSeconds) });
  }
  return out;
}

export interface QuotaMeter {
  readonly vendor: string;
  /** The worst quota window's utilization, 0 to 1. */
  readonly fraction: number;
  readonly level: UsageLevel;
}

/** The host pauses new starts on an account at its quota gate, so "over" is the gate (or a rejected window); "near" is a fraction of it. */
export function quotaLevel(account: AccountVM): { readonly fraction: number; readonly level: UsageLevel } {
  if (!account.quotaKnown) return { fraction: 0, level: "ok" };
  let fraction = 0;
  let rejected = false;
  for (const w of account.windows) {
    fraction = Math.max(fraction, w.utilization);
    rejected = rejected || w.status === "rejected";
  }
  fraction = Math.min(1, Math.max(0, fraction));
  if (rejected) return { fraction, level: "over" };
  return { fraction, level: limitLevel(fraction, account.quotaGate > 0 ? account.quotaGate : 1) };
}

/** One meter per vendor the team's agents run on, for the vendors whose account reports a quota. */
export function quotaMeters(tasks: readonly TaskNodeVM[], accounts: readonly AccountVM[]): readonly QuotaMeter[] {
  const byVendor = new Map(accounts.map((a) => [a.vendor, a]));
  const out: QuotaMeter[] = [];
  const seen = new Set<string>();
  for (const t of tasks) {
    if (t.vendor === "" || seen.has(t.vendor)) continue;
    seen.add(t.vendor);
    const account = byVendor.get(t.vendor);
    if (!account?.quotaKnown) continue;
    out.push({ vendor: t.vendor, ...quotaLevel(account) });
  }
  return out;
}

/** The severity per vendor, which is all a card needs to tint its usage line. */
export function quotaLevels(meters: readonly QuotaMeter[]): ReadonlyMap<string, UsageLevel> {
  return new Map(meters.map((m) => [m.vendor, m.level]));
}

export interface NodeUsageText {
  /** "52.3K tokens". */
  readonly tokens: string;
  /** "$0.27"; empty when the account reports no price (subscription). */
  readonly cost: string;
  /** Input, output and cached tokens, for a tooltip. */
  readonly detail: string;
}

/** What a card shows of a task's usage; null while the task has reported none. */
export function nodeUsageText(usage: UsageVM | null): NodeUsageText | null {
  if (!usage) return null;
  const total = totalTokens(usage);
  if (total === 0 && usage.costMinor === 0 && usage.cachedTokens === 0) return null;
  return {
    tokens: `${formatTokens(total)} tokens`,
    cost: usage.currency === "" ? "" : formatCost(usage.costMinor, usage.currency),
    detail: `Input ${formatTokens(usage.inputTokens)} · output ${formatTokens(usage.outputTokens)} · cached ${formatTokens(usage.cachedTokens)}`,
  };
}

/** 7200 -> "2h", 5400 -> "1h30m", 720 -> "12m", 45 -> "45s". */
export function formatBudgetSeconds(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  if (s < 60) return `${s}s`;
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (h === 0) return `${m}m`;
  return m === 0 ? `${h}h` : `${h}h${String(m).padStart(2, "0")}m`;
}

/** The text of a meter: "5 / 6 agents", "1h40m / 2h". */
export function meterText(meter: BudgetMeter): string {
  return meter.kind === "agents" ? `${meter.used} / ${meter.limit} agents` : `${formatBudgetSeconds(meter.used)} / ${formatBudgetSeconds(meter.limit)}`;
}

/** The sentence a near or exhausted limit gets, or null while it is fine. */
export function budgetWarning(meter: BudgetMeter): string | null {
  if (meter.level === "ok") return null;
  const what = meter.kind === "agents" ? "Agent budget" : "Time budget";
  return `${what} ${meter.level === "over" ? "used up" : "nearly used"}: ${meterText(meter)}`;
}

/** The sentence a near or exhausted quota gets, or null while it is fine. */
export function quotaWarning(meter: QuotaMeter): string | null {
  if (meter.level === "ok") return null;
  const pct = Math.round(meter.fraction * 100);
  return `${meter.vendor} quota ${meter.level === "over" ? "at its limit" : "nearly used"}: ${pct}%`;
}

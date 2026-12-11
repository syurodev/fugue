import { displayView, type TranscriptItemVM } from "../../../data";
import { inspectRow } from "./rowSpec";
import { type SubagentPhase, subagentPhase, subagentStatusLine } from "./subagentModel";
import { isEmptyReasoning } from "./turnModel";

export interface SubagentRun {
  readonly id: string;
  readonly taskId: string;
  readonly title: string;
  readonly prompt: string;
  readonly output: string;
  readonly phase: SubagentPhase;
  readonly statusLine: string;
  readonly danger: boolean;
  readonly stepCount: number;
  readonly durationMillis: number;
  readonly activeTool: string;
  readonly background: boolean;
  readonly item: TranscriptItemVM;
  readonly children: readonly TranscriptItemVM[];
}

export interface SubagentHeaderSummary {
  readonly total: number;
  readonly activeCount: number;
  readonly eyebrow: string;
  readonly headline: string;
  readonly countBadge?: string;
  readonly primaryRun?: SubagentRun;
}

const ACTIVE_PHASES: ReadonlySet<SubagentPhase> = new Set(["running", "background"]);

function runningStatusLine(stepCount: number): string {
  if (stepCount <= 0) return "Running";
  return `Running · ${stepCount} ${stepCount === 1 ? "step" : "steps"}`;
}

/**
 * Extracts subagent runs from transcript items, attaching nested child items matched by `taskId`
 * or parent subagent `id`, and sorting active (`running` / `background`) runs first, then newest first.
 */
export function extractSubagentRuns(items: readonly TranscriptItemVM[]): readonly SubagentRun[] {
  const parents: TranscriptItemVM[] = [];
  const parentIdByKey = new Map<string, string>();

  for (const item of items) {
    if (subagentPhase(item) === null) continue;
    parents.push(item);
    parentIdByKey.set(item.id, item.id);
    if (item.metadata.taskId !== "" && !parentIdByKey.has(item.metadata.taskId)) {
      parentIdByKey.set(item.metadata.taskId, item.id);
    }
  }

  if (parents.length === 0) return [];

  const childrenByParent = new Map<string, TranscriptItemVM[]>();
  for (const item of items) {
    if (item.metadata.taskId === "" || isEmptyReasoning(item)) continue;
    const parentId = parentIdByKey.get(item.metadata.taskId);
    if (!parentId || parentId === item.id) continue;
    const list = childrenByParent.get(parentId);
    if (list) list.push(item);
    else childrenByParent.set(parentId, [item]);
  }

  const runs: SubagentRun[] = parents.map((item) => {
    const phase = subagentPhase(item) ?? "ended";
    const view = displayView(item);
    const spec = inspectRow(item);
    const children = childrenByParent.get(item.id) ?? [];
    const workSteps = children.filter((c) => c.kind !== "assistant_message" && c.kind !== "reasoning").length;
    const stepCount = Math.max(item.metadata.stepCount, workSteps);
    const status = subagentStatusLine(item);

    return {
      id: item.id,
      taskId: item.metadata.taskId,
      title: spec.query || view.title || item.metadata.tool || "Subagent",
      prompt: view.input,
      output: view.text,
      phase,
      statusLine: status?.text ?? runningStatusLine(stepCount),
      danger: status?.danger ?? false,
      stepCount,
      durationMillis: item.metadata.durationMillis,
      activeTool: item.metadata.tool,
      background: item.metadata.background,
      item,
      children,
    };
  });

  // Sort active runs first, preserving reverse chronological order within each group.
  return [...runs].reverse().sort((a, b) => {
    const aActive = ACTIVE_PHASES.has(a.phase) ? 0 : 1;
    const bActive = ACTIVE_PHASES.has(b.phase) ? 0 : 1;
    return aActive - bActive;
  });
}

/** Summarizes subagent runs for the compact nested Composer Header Bar button. */
export function summarizeSubagents(runs: readonly SubagentRun[], fallbackBackgroundCount = 0): SubagentHeaderSummary {
  const total = Math.max(runs.length, fallbackBackgroundCount);
  if (total === 0) {
    return { total: 0, activeCount: 0, eyebrow: "", headline: "" };
  }

  const activeRuns = runs.filter((r) => ACTIVE_PHASES.has(r.phase));
  const activeCount = Math.max(activeRuns.length, fallbackBackgroundCount);
  const primaryRun = activeRuns[0] ?? runs[0];

  if (activeCount > 0) {
    const eyebrow = activeCount === 1 ? "Subagent" : "Subagents";
    const headline = primaryRun?.title ?? `${activeCount} running`;
    const extra = total - 1;
    return {
      total,
      activeCount,
      eyebrow,
      headline,
      countBadge: extra > 0 ? `+${extra}` : undefined,
      primaryRun,
    };
  }

  const eyebrow = total === 1 ? "Subagent" : "Subagents";
  const headline = primaryRun?.title ?? `${total} completed`;
  return {
    total,
    activeCount: 0,
    eyebrow,
    headline,
    countBadge: total > 1 ? String(total) : undefined,
    primaryRun,
  };
}

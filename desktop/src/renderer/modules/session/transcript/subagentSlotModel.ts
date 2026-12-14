import { displayView, type TranscriptItemVM } from "../../../data";
import { inspectRow, isRunning, stepObject } from "./rowSpec";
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
  /** The steps running right now, oldest first; always empty for a run that is not active. */
  readonly runningSteps: readonly TranscriptItemVM[];
  readonly item: TranscriptItemVM;
  readonly children: readonly TranscriptItemVM[];
}

export interface SubagentHeaderSummary {
  readonly total: number;
  readonly activeCount: number;
  readonly headline: string;
}

const ACTIVE_PHASES: ReadonlySet<SubagentPhase> = new Set(["running", "background"]);

// Messages and thoughts stream, and a notice (a hook run, a compaction) is not a tool step: none of them is "the step".
const NOT_STEP_KINDS: ReadonlySet<string> = new Set(["assistant_message", "reasoning", "user_message", "notice"]);

/** A tool step that is in progress: `isRunning` (running, pending, waiting, streaming), the one test the rows and group headers read. */
export function isRunningStep(item: TranscriptItemVM): boolean {
  return !NOT_STEP_KINDS.has(item.kind) && isRunning(item);
}

const oneLine = (text: string): string => text.replace(/\s+/g, " ").trim();

/** A step as the row reads it, in two parts: the verb (`Running`, `Reading`, `Waiting for approval`) and its object (the command, the path). */
export function stepParts(item: TranscriptItemVM): { readonly label: string; readonly object: string } {
  const spec = inspectRow(item);
  return { label: spec.label, object: oneLine(stepObject(item, spec)) };
}

/** `Running go test ./...`: one line, for the subagents list. */
export function stepText(item: TranscriptItemVM): string {
  const { label, object } = stepParts(item);
  return object ? `${label} ${object}` : label;
}

/** What the Now bar of an active run says. */
export interface NowBarModel {
  /** `step`: a step is in progress; `idle`: none is. */
  readonly mode: "step" | "idle";
  /** The step waits for the user: the bar takes the warning tone. */
  readonly warning: boolean;
  readonly label: string;
  /** The step's object on one line (the first line of a command). */
  readonly object: string;
  /** Other steps in progress besides the one shown. */
  readonly more: number;
  /** The tooltip: the verb and the whole command (every line), then `+N running`. */
  readonly tooltip: string;
}

/** The Now bar of a run, or null when the run is not active. A step that waits for the user outranks the others. */
export function nowBar(run: Pick<SubagentRun, "phase" | "runningSteps">): NowBarModel | null {
  if (!ACTIVE_PHASES.has(run.phase)) return null;
  const steps = run.runningSteps;
  const waiting = steps.findLast((s) => inspectRow(s).warning);
  const focus = waiting ?? steps.at(-1);
  if (!focus) {
    const label = run.phase === "background" ? "Waiting for the next step" : "Thinking…";
    return { mode: "idle", warning: false, label, object: "", more: 0, tooltip: label };
  }
  const spec = inspectRow(focus);
  const object = oneLine(stepObject(focus, spec));
  const more = steps.length - 1;
  // A command keeps its lines in the tooltip; every other object is already one line.
  const whole = spec.verb === "ran" && spec.command ? spec.command.trim() : object;
  const base = whole ? `${spec.label} ${whole}` : spec.label;
  return { mode: "step", warning: spec.warning, label: spec.label, object, more, tooltip: more > 0 ? `${base}\n+${more} running` : base };
}

/** The steps of `children` in progress: one pass, in order. */
export function collectRunningSteps(children: readonly TranscriptItemVM[]): readonly TranscriptItemVM[] {
  const out: TranscriptItemVM[] = [];
  for (const child of children) if (isRunningStep(child)) out.push(child);
  return out;
}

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
    const runningSteps = ACTIVE_PHASES.has(phase) ? collectRunningSteps(children) : [];
    const newest = runningSteps.findLast((s) => inspectRow(s).warning) ?? runningSteps.at(-1);

    return {
      id: item.id,
      taskId: item.metadata.taskId,
      title: spec.query || view.title || item.metadata.tool || "Subagent",
      prompt: view.input,
      output: view.text,
      phase,
      statusLine: newest ? stepText(newest) : (status?.text ?? runningStatusLine(stepCount)),
      danger: status?.danger ?? false,
      stepCount,
      durationMillis: item.metadata.durationMillis,
      activeTool: item.metadata.tool,
      background: item.metadata.background,
      runningSteps,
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

/** Summarizes subagent runs for the compact nested Composer Header Bar button (its tooltip and aria-label). */
export function summarizeSubagents(runs: readonly SubagentRun[], fallbackBackgroundCount = 0): SubagentHeaderSummary {
  const total = Math.max(runs.length, fallbackBackgroundCount);
  if (total === 0) {
    return { total: 0, activeCount: 0, headline: "" };
  }

  const activeRuns = runs.filter((r) => ACTIVE_PHASES.has(r.phase));
  const activeCount = Math.max(activeRuns.length, fallbackBackgroundCount);
  const primaryRun = activeRuns[0] ?? runs[0];
  const headline = primaryRun?.title ?? (activeCount > 0 ? `${activeCount} running` : `${total} completed`);
  return { total, activeCount, headline };
}

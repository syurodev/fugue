import { displayView, type TranscriptItemVM } from "../../../data";
import { inspectRow, isRunning, isWaiting, type RowSpec } from "./rowSpec";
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

const MESSAGE_KINDS: ReadonlySet<string> = new Set(["assistant_message", "reasoning", "user_message"]);

/** A tool step that works now. Thoughts and messages stream too, but they are not steps; a step that waits for the user is not running. */
export function isRunningStep(item: TranscriptItemVM): boolean {
  return !MESSAGE_KINDS.has(item.kind) && isRunning(item) && !isWaiting(item);
}

const oneLine = (text: string): string => text.replace(/\s+/g, " ").trim();

function stepObject(spec: RowSpec): string {
  switch (spec.verb) {
    case "read":
    case "edited":
    case "created":
    case "deleted":
      return spec.path;
    case "listed":
      return spec.dir;
    case "fetched":
      return spec.url;
    case "called":
      return spec.toolName;
    default:
      return spec.query;
  }
}

/** A step as the row reads it, in two parts: the running verb (`Running`, `Reading`) and its object (the command, the path). */
export function stepParts(item: TranscriptItemVM): { readonly label: string; readonly object: string } {
  const spec = inspectRow(item);
  return { label: spec.label, object: oneLine(stepObject(spec)) };
}

/** `Running go test ./...`: one line, for the subagents list. */
export function stepText(item: TranscriptItemVM): string {
  const { label, object } = stepParts(item);
  return object ? `${label} ${object}` : label;
}

/** What the Now bar of an active run says. */
export interface NowBarModel {
  /** `step`: a step runs; `idle`: none does. */
  readonly mode: "step" | "idle";
  readonly label: string;
  readonly object: string;
  /** Other steps running at the same time besides the newest one. */
  readonly more: number;
  /** The whole line as plain text, for the tooltip. */
  readonly text: string;
}

/** The Now bar of a run, or null when the run is not active. */
export function nowBar(run: Pick<SubagentRun, "phase" | "runningSteps">): NowBarModel | null {
  if (!ACTIVE_PHASES.has(run.phase)) return null;
  const newest = run.runningSteps.at(-1);
  if (!newest) {
    const label = run.phase === "background" ? "Waiting for the next step" : "Thinking…";
    return { mode: "idle", label, object: "", more: 0, text: label };
  }
  const { label, object } = stepParts(newest);
  const more = run.runningSteps.length - 1;
  const base = object ? `${label} ${object}` : label;
  return { mode: "step", label, object, more, text: more > 0 ? `${base} +${more} running` : base };
}

/** The steps of `children` that run now: one pass, in order. */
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
    const newest = runningSteps.at(-1);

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

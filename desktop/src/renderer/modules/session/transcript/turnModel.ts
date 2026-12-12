// The transcript as rows (desktop-app §5.4): messages stand alone and the work
// items of one turn between two messages fold into one "Worked for …" group.
// A thought between two work items belongs to that group; a thought before the first one,
// or after the last one, keeps its own row. Inside a group, four or more neighbours of one
// kind fold into one summary.

import type { TranscriptItemVM } from "../../../data";
import { displayView } from "../../../data";
import { compactionPhase } from "./compactedModel";
import { isHookNotice } from "./hookModel";
import { commandTitle, formatDuration, inspectRow, isRunning, type RowVerb, summaryLabel } from "./rowSpec";
import { subagentPhase } from "./subagentModel";
import { isEmptyTurnDiff } from "./turnDiffModel";

const WORK_KINDS: ReadonlySet<string> = new Set(["tool_call", "file_change", "subagent", "command"]);

/** A finished thought with nothing to show: Claude sends a signed block without text. It draws nothing and breaks nothing. */
export function isEmptyReasoning(item: TranscriptItemVM): boolean {
  return (
    item.kind === "reasoning" &&
    item.streaming === undefined &&
    displayView(item).text === "" &&
    item.metadata.reasoningState !== "redacted" &&
    item.metadata.durationMillis <= 0
  );
}

/**
 * Items that draw nothing: token usage, the quota windows of a rate-limit frame (Claude sends them in
 * the middle of a turn) and the turn_diff the host records for a turn that changed no files.
 * Like an empty thought they break nothing, so they must not close a "Worked" group.
 */
function isInvisibleItem(item: TranscriptItemVM): boolean {
  return item.kind === "usage" || item.kind === "quota" || (item.kind === "turn_diff" && isEmptyTurnDiff(item));
}

/** Four or more neighbours of one kind fold into one line (v0.11). */
export const SUMMARY_MIN_RUN = 4;

export type TranscriptRow =
  | { readonly type: "user"; readonly key: string; readonly item: TranscriptItemVM }
  | { readonly type: "assistant"; readonly key: string; readonly item: TranscriptItemVM; readonly footer?: string }
  | { readonly type: "reasoning"; readonly key: string; readonly item: TranscriptItemVM }
  | { readonly type: "work"; readonly key: string; readonly items: readonly TranscriptItemVM[] }
  | { readonly type: "other"; readonly key: string; readonly item: TranscriptItemVM }
  /** A pending approval of this session: rendered by the approval card, not part of the stored transcript. */
  | { readonly type: "pending"; readonly key: string; readonly requestId: string };

function buildSubagentParentMap(items: readonly TranscriptItemVM[]): Map<string, string> {
  const parentByKey = new Map<string, string>();
  for (const item of items) {
    if (subagentPhase(item) === null && inspectRow(item).verb !== "subagent") continue;
    parentByKey.set(item.id, item.id);
    if (item.metadata.taskId !== "" && !parentByKey.has(item.metadata.taskId)) {
      parentByKey.set(item.metadata.taskId, item.id);
    }
  }
  return parentByKey;
}

function subagentParentId(item: TranscriptItemVM, parentByKey: ReadonlyMap<string, string>): string | undefined {
  if (item.metadata.taskId === "") return undefined;
  const parentId = parentByKey.get(item.metadata.taskId);
  return parentId && parentId !== item.id ? parentId : undefined;
}

/** `footers` maps an assistant message id to its completed-turn footer (turnMetaModel). */
export function buildRows(items: readonly TranscriptItemVM[], footers?: ReadonlyMap<string, string>): TranscriptRow[] {
  const parentByKey = buildSubagentParentMap(items);
  // The turns that compact the context: the CLI fires its SessionStart:compact hooks inside them, and those hooks alone are not work.
  const compactionTurns = new Set(items.filter((item) => compactionPhase(item) !== undefined).map((item) => item.turnId));
  const rows: TranscriptRow[] = [];
  let run: TranscriptItemVM[] = [];
  let runIds = new Set<string>();
  const flush = () => {
    // A compaction turn's hook runs are not work: without a tool or approval beside them they stand as quiet rows
    // next to the compaction instead of a "Worked for 53ms" group (FUG-270).
    const head0 = run[0];
    if (head0 && compactionTurns.has(head0.turnId) && run.every(isHookNotice)) {
      for (const hook of run) rows.push({ type: "other", key: hook.id, item: hook });
      run = [];
      runIds = new Set();
      return;
    }
    // A thought that ends the run has no work after it: it leaves the group and stands as its own row.
    let end = run.length;
    while (end > 0 && run[end - 1]?.kind === "reasoning") end--;
    const head = run[0];
    if (head && end > 0) rows.push({ type: "work", key: `work:${head.id}`, items: run.slice(0, end) });
    for (const thought of run.slice(end)) rows.push({ type: "reasoning", key: thought.id, item: thought });
    run = [];
    runIds = new Set();
  };
  const pushRun = (item: TranscriptItemVM) => {
    run.push(item);
    runIds.add(item.id);
  };
  for (const item of items) {
    if (isEmptyReasoning(item) || isInvisibleItem(item)) continue;
    // A subagent's own messages and thoughts belong to SubagentsSlot even when its parent
    // row is outside the loaded page and so cannot be resolved here.
    if ((item.kind === "assistant_message" || item.kind === "reasoning") && item.metadata.taskId !== "") continue;
    const parentId = subagentParentId(item, parentByKey);
    if (parentId !== undefined) {
      // Subagent child messages/thoughts/non-work belong exclusively to SubagentsSlot;
      // child work items only ride the lead's current work group when their parent subagent is in it.
      if (!WORK_KINDS.has(item.kind) || !runIds.has(parentId)) continue;
    }
    // An approval or question that waits for the user is a work row too (a warning row in the group).
    const work = WORK_KINDS.has(item.kind) || isHookNotice(item);
    // Only a thought inside a run of work folds in; one that starts a segment stands alone.
    const folded = item.kind === "reasoning" && run[0] !== undefined && run[0].turnId === item.turnId;
    if (work || folded) {
      if (run[0] && run[0].turnId !== item.turnId) flush();
      pushRun(item);
      continue;
    }
    flush();
    switch (item.kind) {
      case "user_message":
        rows.push({ type: "user", key: item.id, item });
        break;
      case "assistant_message":
        {
          const footer = footers?.get(item.id);
          rows.push(footer ? { type: "assistant", key: item.id, item, footer } : { type: "assistant", key: item.id, item });
        }
        break;
      case "reasoning":
        rows.push({ type: "reasoning", key: item.id, item });
        break;
      case "approval":
        pushRun(item);
        break;
      case "turn_diff":
        rows.push({ type: "other", key: item.id, item });
        break;
      default:
        rows.push({ type: "other", key: item.id, item });
    }
  }
  flush();
  return rows;
}

/** Items of a group, split into single rows and summary runs. */
export type GroupEntry =
  | { readonly type: "item"; readonly key: string; readonly item: TranscriptItemVM; readonly children?: readonly TranscriptItemVM[] }
  | { readonly type: "summary"; readonly key: string; readonly verb: RowVerb; readonly label: string; readonly items: readonly TranscriptItemVM[] };

export function groupEntries(items: readonly TranscriptItemVM[]): GroupEntry[] {
  const parentByTask = buildSubagentParentMap(items);
  const childrenByParent = new Map<string, TranscriptItemVM[]>();
  const topItems: TranscriptItemVM[] = [];
  for (const item of items) {
    const parentId = subagentParentId(item, parentByTask);
    if (parentId) {
      const list = childrenByParent.get(parentId);
      if (list) list.push(item);
      else childrenByParent.set(parentId, [item]);
      continue;
    }
    topItems.push(item);
  }

  // A thought with text is a visible entry of its own: it never folds into a summary and ends the run around it.
  const verbs = topItems.map((i) => (i.kind === "reasoning" ? ("thought" as const) : inspectRow(i).verb));
  const out: GroupEntry[] = [];
  let i = 0;
  while (i < topItems.length) {
    let j = i;
    while (j < topItems.length && verbs[j] === verbs[i]) j++;
    const slice = topItems.slice(i, j);
    const verb = verbs[i] ?? "called";
    const hasNested = slice.some((item) => (childrenByParent.get(item.id)?.length ?? 0) > 0);
    // Rows that wait for the user or carry nested subagent work stay visible; they are never folded away.
    if (verb !== "thought" && slice.length >= SUMMARY_MIN_RUN && verb !== "approval" && verb !== "question" && !hasNested) {
      out.push({ type: "summary", key: `sum:${slice[0]?.id}`, verb, label: summaryLabel(verb, slice.length), items: slice });
    } else {
      for (const item of slice) {
        const children = childrenByParent.get(item.id);
        out.push(children && children.length > 0 ? { type: "item", key: item.id, item, children } : { type: "item", key: item.id, item });
      }
    }
    i = j;
  }
  return out;
}

export function groupRunning(items: readonly TranscriptItemVM[]): boolean {
  return items.some(isRunning);
}

/** "Worked for 19s": first item's start to last item's end when the host gave times, else the tool durations. */
export function workedLabel(items: readonly TranscriptItemVM[]): string {
  const start = Date.parse(items[0]?.createdAt ?? "");
  const end = Date.parse(items[items.length - 1]?.updatedAt ?? "");
  const wall = Number.isFinite(start) && Number.isFinite(end) && end > start ? end - start : 0;
  const total = wall || items.reduce((sum, i) => sum + i.metadata.durationMillis, 0);
  return total > 0 ? `Worked for ${formatDuration(total)}` : "Worked";
}

/** The step in progress, for the header of a running group. */
export function currentStep(items: readonly TranscriptItemVM[]): string {
  const live = [...items].reverse().find(isRunning) ?? items[items.length - 1];
  if (!live) return "Working…";
  if (live.kind === "reasoning") return "Thinking…";
  const spec = inspectRow(live);
  const object = spec.path || spec.query || spec.command || spec.url || spec.dir || spec.toolName || displayView(live).title;
  return object ? `${spec.label} ${commandTitle(object)}` : spec.label;
}

/** The turn of the last user message: reopening a session starts the view there. */
export function lastTurnAnchorKey(items: readonly TranscriptItemVM[]): string | undefined {
  for (let i = items.length - 1; i >= 0; i--) {
    const item = items[i];
    if (item?.kind === "user_message") return item.id;
  }
  return undefined;
}

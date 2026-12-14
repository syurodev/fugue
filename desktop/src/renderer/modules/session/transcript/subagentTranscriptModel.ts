import { displayView, type TranscriptItemVM } from "../../../data";
import { buildRows, currentStep, groupRunning, type TranscriptRow, workedLabel } from "./turnModel";

/** A row of the subagent Transcript view: the main transcript's rows, plus the few lines only a subagent has. */
export type SubagentTranscriptRow =
  | TranscriptRow
  /** `Model Sonnet 5.5` under the prompt. */
  | { readonly type: "model"; readonly key: string; readonly label: string }
  /** The run is still working: three dots at the end. */
  | { readonly type: "live"; readonly key: string }
  /** Nothing but the prompt so far: a running subagent has not spoken yet, a finished one recorded no steps. */
  | { readonly type: "empty"; readonly key: string; readonly active: boolean };

export interface SubagentTranscriptInput {
  /** The Subagent item itself: the prompt and the final report are drawn as items cloned from it. */
  readonly item: TranscriptItemVM;
  readonly prompt: string;
  readonly output: string;
  readonly children: readonly TranscriptItemVM[];
  /** `running` or `background`. */
  readonly active: boolean;
}

/** A child as the main transcript's grouping sees it: nested items carry the task id, which would hide them as another run's. */
const detached = new WeakMap<TranscriptItemVM, TranscriptItemVM>();

function detach(child: TranscriptItemVM): TranscriptItemVM {
  if (child.metadata.taskId === "") return child;
  let clone = detached.get(child);
  if (!clone) {
    clone = { ...child, metadata: { ...child.metadata, taskId: "" } };
    detached.set(child, clone);
  }
  return clone;
}

/** "claude-sonnet-4-6" as "Sonnet 4.6", "claude-haiku-5-5-20260101" as "Haiku 5.5"; any other name is kept as given. */
function modelDisplayName(model: string): string {
  const name = model.trim();
  const m = /^claude-([a-z]+)((?:-\d{1,2})+)(?:-\d{8})?$/.exec(name);
  if (!m?.[1] || !m[2]) return name;
  const family = m[1].charAt(0).toUpperCase() + m[1].slice(1);
  return `${family} ${m[2].slice(1).replaceAll("-", ".")}`;
}

/** The model the subagent answered with: its first message that names one, else any child that does. */
function subagentModel(children: readonly TranscriptItemVM[]): string {
  const named = children.find((c) => c.kind === "assistant_message" && c.metadata.model !== "") ?? children.find((c) => c.metadata.model !== "");
  return named ? modelDisplayName(named.metadata.model) : "";
}

/** The prompt and report items of a run, kept per Subagent item and text so an unchanged one is the same object and its row is not drawn again. */
const synthesized = new WeakMap<TranscriptItemVM, Map<string, { readonly text: string; readonly item: TranscriptItemVM }>>();

/**
 * A user or assistant item of the subagent's own, cloned from its Subagent item so it needs no fixture of its own.
 * The report is dated by the end of the run (the item's last update), the prompt by its start.
 */
function synthetic(from: TranscriptItemVM, id: string, kind: "user_message" | "assistant_message", text: string): TranscriptItemVM {
  const kept = synthesized.get(from)?.get(id);
  if (kept?.text === text) return kept.item;
  const created: TranscriptItemVM = {
    ...from,
    id,
    kind,
    createdAt: kind === "assistant_message" ? from.updatedAt : from.createdAt,
    streaming: undefined,
    metadata: { ...from.metadata, taskId: "", model: "", origin: "", status: "succeeded", tool: "" },
    view: { ...from.view, text, input: "", title: "", truncated: false, cutAt: 0, omittedBytes: 0, steps: [], files: [] },
  };
  const byId = synthesized.get(from) ?? new Map();
  byId.set(id, { text, item: created });
  synthesized.set(from, byId);
  return created;
}

/**
 * The Transcript view of a subagent, through the main transcript's own pipeline: the prompt as a user message, a
 * `Model` line, the children grouped as `buildRows` groups them (one collapsed work group between messages), the
 * final report when it adds something, and the live dots while the run works.
 */
export function buildSubagentTranscriptRows(input: SubagentTranscriptInput): readonly SubagentTranscriptRow[] {
  const { item, prompt, output, children, active } = input;
  const rows: SubagentTranscriptRow[] = [];
  if (prompt.trim() !== "") rows.push({ type: "user", key: `prompt:${item.id}`, item: synthetic(item, `prompt:${item.id}`, "user_message", prompt) });
  const model = subagentModel(children);
  if (model !== "") rows.push({ type: "model", key: `model:${item.id}`, label: model });

  // An assistant message with no text draws nothing (the Events view skips it too).
  const body = buildRows(children.filter((c) => c.kind !== "assistant_message" || displayView(c).text.trim() !== "").map(detach));
  rows.push(...body);

  const lastMessage = body.findLast((r) => r.type === "assistant");
  const lastText = lastMessage?.type === "assistant" ? displayView(lastMessage.item).text.trim() : undefined;
  const report = output.trim();
  const hasReport = report !== "" && report !== lastText;
  if (hasReport) rows.push({ type: "assistant", key: `report:${item.id}`, item: synthetic(item, `report:${item.id}`, "assistant_message", output) });

  if (body.length === 0 && !hasReport) rows.push({ type: "empty", key: `empty:${item.id}`, active });
  else if (active) rows.push({ type: "live", key: `live:${item.id}` });
  return rows;
}

/** How many calls of a group failed: the field the row itself reads for its failed state. */
function failedCount(items: readonly TranscriptItemVM[]): number {
  return items.filter((i) => i.metadata.status === "failed").length;
}

/**
 * The header of a work group in the Transcript view: the main transcript's line, with `· N failed` when calls failed,
 * so a failure is visible while the group is closed.
 */
export function subagentGroupLabel(items: readonly TranscriptItemVM[]): string {
  const running = groupRunning(items);
  const failed = failedCount(items);
  return `${running ? currentStep(items) : workedLabel(items)}${failed > 0 ? ` · ${failed} failed` : ""}`;
}

/**
 * A group of the Transcript view opens by itself only when it has a failed call. A running group stays closed:
 * its header and the live dots show the activity, and an open one would draw every child again for each new one.
 */
export function subagentGroupOpenByDefault(items: readonly TranscriptItemVM[]): boolean {
  return !groupRunning(items) && failedCount(items) > 0;
}

/**
 * Whether the view keeps following the tail after the run ended: when it ends while the user is at the bottom, the
 * render that adds the final report still follows, so the report is in view; a user who read above stays there.
 */
export function keepFollowingAfterEnd(wasActive: boolean, active: boolean, pinned: boolean, kept: boolean): boolean {
  if (wasActive && !active) return pinned;
  return kept;
}

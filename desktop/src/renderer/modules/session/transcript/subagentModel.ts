// How a subagent item reads (FUG-238): its phase, the status line of its row and the count of subagents
// running in the background. Pure, so the text is testable without a DOM. Only subagent items carry the
// host's tally; a Task tool call of an older vendor stays a plain tool row.

import type { TranscriptItemVM } from "../../../data";
import { formatDuration } from "./rowSpec";

export type SubagentPhase = "running" | "background" | "finished" | "failed" | "stopped" | "ended";

/** The phase of a subagent item, or null for any other item. A background run stays "background" until the vendor reports its end. */
export function subagentPhase(item: TranscriptItemVM): SubagentPhase | null {
  if (item.kind !== "subagent") return null;
  switch (item.metadata.status) {
    case "succeeded":
      return "finished";
    case "failed":
      return "failed";
    case "cancelled":
      return "stopped";
    case "pending":
    case "running":
      return item.metadata.background ? "background" : "running";
    default:
      return "ended";
  }
}

const HEADLINES: Readonly<Record<Exclude<SubagentPhase, "running">, string>> = {
  background: "Running in background",
  finished: "Finished",
  failed: "Failed",
  stopped: "Stopped",
  ended: "Ended",
};

/**
 * The right-hand text of a subagent row: "Running in background · 12 steps · 3m 2s · Bash". A foreground run
 * that has not ended returns null: it keeps the plain "running…" and the step badge.
 */
export function subagentStatusLine(item: TranscriptItemVM): { readonly text: string; readonly danger: boolean } | null {
  const phase = subagentPhase(item);
  if (phase === null || phase === "running") return null;
  const m = item.metadata;
  const parts = [HEADLINES[phase]];
  if (m.stepCount > 0) parts.push(`${m.stepCount} ${m.stepCount === 1 ? "step" : "steps"}`);
  if (m.durationMillis > 0) parts.push(formatDuration(m.durationMillis));
  if (phase === "background" && m.tool !== "") parts.push(m.tool);
  return { text: parts.join(" · "), danger: phase === "failed" };
}

/** The subagents of these items that still run in the background, oldest first. */
export function backgroundAgents(items: readonly TranscriptItemVM[]): readonly TranscriptItemVM[] {
  return items.filter((item) => subagentPhase(item) === "background");
}

/** "2 agents running in background"; empty for none. */
export function backgroundAgentsLabel(count: number): string {
  if (count <= 0) return "";
  return `${count} ${count === 1 ? "agent" : "agents"} running in background`;
}

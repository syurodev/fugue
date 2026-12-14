import type { SubagentHeaderSummary, SubagentRun } from "../transcript/subagentSlotModel";

/** How many avatars the header button shows before the `+N` circle takes the next position. */
export const MAX_SUBAGENT_AVATARS = 3;

export const SUBAGENT_TINTS = ["red", "orange", "yellow", "green", "teal", "blue", "violet", "pink"] as const;
export type SubagentTint = (typeof SUBAGENT_TINTS)[number];

/** `active` is a running or background run, `danger` an ended run that failed, `none` an ended run. */
export type SubagentAvatarStatus = "active" | "danger" | "none";

export interface SubagentAvatarSpec {
  readonly key: string;
  /** Upper-case first letter of the run title; empty when the title is blank (the avatar then shows the Bot icon). */
  readonly initial: string;
  /** Absent for a placeholder, which is neutral. */
  readonly tint?: SubagentTint;
  readonly status: SubagentAvatarStatus;
}

export interface SubagentAvatarGroup {
  readonly avatars: readonly SubagentAvatarSpec[];
  /** Runs past the visible avatars; 0 means no `+N` circle. */
  readonly overflow: number;
}

/** FNV-1a, so a run keeps its tint for as long as its id lives. */
function hashOf(text: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i += 1) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

export function tintOf(id: string): SubagentTint {
  return SUBAGENT_TINTS[hashOf(id) % SUBAGENT_TINTS.length] as SubagentTint;
}

function statusOf(run: SubagentRun): SubagentAvatarStatus {
  if (run.phase === "running" || run.phase === "background") return "active";
  return run.danger ? "danger" : "none";
}

/**
 * Maps runs (already active first, then newest first) and the total to the avatars on the header button.
 * With more than `max` in total the first `max` runs show and `overflow` is total minus `max`. A total above the run count
 * (background agents with no transcript item yet) fills the missing positions with neutral placeholders.
 */
export function buildSubagentAvatars(runs: readonly SubagentRun[], total: number, max: number = MAX_SUBAGENT_AVATARS): SubagentAvatarGroup {
  const count = Math.max(total, 0);
  const shown = Math.min(count, max);
  const avatars: SubagentAvatarSpec[] = [];
  for (let i = 0; i < shown; i += 1) {
    const run = runs[i];
    if (!run) {
      avatars.push({ key: `placeholder-${i}`, initial: "", status: "none" });
      continue;
    }
    avatars.push({ key: run.id, initial: Array.from(run.title.trim())[0]?.toUpperCase() ?? "", tint: tintOf(run.id), status: statusOf(run) });
  }
  return { avatars, overflow: count - shown };
}

/** Tooltip text: the headline with the counts, for example `Explore the repo · 2 running, 9 total`. */
export function subagentTooltip(summary: SubagentHeaderSummary): string {
  const counts = summary.activeCount > 0 ? `${summary.activeCount} running, ${summary.total} total` : `${summary.total} total`;
  return summary.headline ? `${summary.headline} · ${counts}` : counts;
}

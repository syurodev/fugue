import type { SubagentRun } from "../transcript/subagentSlotModel";

const MAX_AVATARS = 3;
const MAX_HEADLINE = 80;
const MAX_COUNT_LABEL = 99;

// Non-status tones only: red, orange, yellow and green already mean danger, warning and success on the dots.
const TINTS = ["teal", "blue", "violet", "pink"] as const;
export type SubagentTint = (typeof TINTS)[number];

/** `active` is a running or background run, `danger` an ended run that failed, `none` an ended run. */
export type SubagentAvatarStatus = "active" | "danger" | "none";

export interface SubagentAvatarSpec {
  readonly key: string;
  /** One letter or digit from the run title; empty when there is none (the avatar then shows the Bot icon). */
  readonly initial: string;
  /** Absent for a placeholder, which is neutral. */
  readonly tint?: SubagentTint;
  readonly status: SubagentAvatarStatus;
}

export interface SubagentAvatarGroup {
  readonly avatars: readonly SubagentAvatarSpec[];
  /** Runs past the visible avatars; 0 means no `+N` circle. */
  readonly overflow: number;
  /** The text in the `+N` circle, `99+` past 99. */
  readonly overflowLabel: string;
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

function graphemes(text: string): string[] {
  if (typeof Intl !== "undefined" && "Segmenter" in Intl) {
    return Array.from(new Intl.Segmenter(undefined, { granularity: "grapheme" }).segment(text), (s) => s.segment);
  }
  return Array.from(text);
}

/** The first letter or digit of the title, upper-cased unless that would make it longer (for example the German sharp s). */
function initialOf(title: string): string {
  const first = graphemes(title).find((g) => /[\p{L}\p{N}]/u.test(g));
  if (!first) return "";
  const upper = first.toUpperCase();
  return graphemes(upper).length === 1 ? upper : first;
}

function statusOf(run: SubagentRun): SubagentAvatarStatus {
  if (run.phase === "running" || run.phase === "background") return "active";
  return run.danger ? "danger" : "none";
}

/**
 * Maps runs (already active first, then newest first) and the total to the avatars on the header button.
 * With more than 3 in total the first 3 runs show and `overflow` is the rest. A total above the run count (background
 * agents with no transcript item yet) fills the missing positions with neutral placeholders; when `activeCount` is above
 * the number of active runs, that many placeholders are marked active.
 */
export function buildSubagentAvatars(runs: readonly SubagentRun[], total: number, activeCount: number): SubagentAvatarGroup {
  const count = Math.max(total, 0);
  const shown = Math.min(count, MAX_AVATARS);
  let unseenActive = Math.max(activeCount - runs.filter((r) => statusOf(r) === "active").length, 0);
  const avatars: SubagentAvatarSpec[] = [];
  for (let i = 0; i < shown; i += 1) {
    const run = runs[i];
    if (!run) {
      const status: SubagentAvatarStatus = unseenActive > 0 ? "active" : "none";
      if (status === "active") unseenActive -= 1;
      avatars.push({ key: `placeholder-${i}`, initial: "", status });
      continue;
    }
    avatars.push({ key: run.id, initial: initialOf(run.title), tint: TINTS[hashOf(run.id) % TINTS.length] as SubagentTint, status: statusOf(run) });
  }
  const overflow = count - shown;
  return { avatars, overflow, overflowLabel: overflow > MAX_COUNT_LABEL ? `${MAX_COUNT_LABEL}+` : `+${overflow}` };
}

/** Ended runs that failed, over every run (the avatars show only the first 3). */
export function failedCount(runs: readonly SubagentRun[]): number {
  return runs.filter((r) => statusOf(r) === "danger").length;
}

function clip(text: string): string {
  const chars = Array.from(text);
  return chars.length > MAX_HEADLINE
    ? `${chars
        .slice(0, MAX_HEADLINE - 1)
        .join("")
        .trimEnd()}…`
    : text;
}

/** Tooltip text: the headline with the counts, for example `Explore the repo · 2 running, 9 total, 1 failed`. */
export function subagentTooltip(summary: { readonly total: number; readonly activeCount: number; readonly headline: string }, failed: number): string {
  const parts = summary.activeCount > 0 ? [`${summary.activeCount} running`, `${summary.total} total`] : [`${summary.total} total`];
  if (failed > 0) parts.push(`${failed} failed`);
  const counts = parts.join(", ");
  return summary.headline ? `${clip(summary.headline)} · ${counts}` : counts;
}

/** The button's accessible name; unchanged from before when nothing failed. */
export function subagentAriaLabel(summary: { readonly total: number; readonly activeCount: number }, failed: number): string {
  const noun = (n: number) => (n === 1 ? "subagent" : "subagents");
  const tail = failed > 0 ? `, ${failed} failed` : "";
  return summary.activeCount > 0
    ? `${summary.activeCount} running ${noun(summary.activeCount)}, ${summary.total} total${tail}. Open subagents`
    : `${summary.total} ${noun(summary.total)}${tail}. Open subagents`;
}
